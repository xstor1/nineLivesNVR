"""Turns SigLIP 2 into the files that nvr searches with.

`NAME-image-*.onnx` takes `images` [n, 3, size, size], normalised, and gives
`vectors` [n, width] of length one. `NAME-text-*.onnx` does the same for
`tokens` [n, length, width]. These are rows of `NAME-tokens.bin`: the table of
all tokens is two thirds of the whole model, but a question needs only a few
rows, so nvr reads them from the disk and does not keep the table in memory. A
row is a scale as a 32-bit number followed by `width` 8-bit integers.

`NAME-pieces.bin` says how to split a text into tokens, see `crates/search/src/pieces.rs`.
"""

import argparse
import hashlib
import json
import pathlib
import shutil
import struct
import urllib.request

import numpy
import onnx
import onnxruntime
import torch
from onnxruntime.quantization import QuantType, quantize_dynamic
from onnxruntime.transformers.float16 import convert_float_to_float16
from transformers import AutoModel

MODELS = {
    "siglip2-b16-224": {
        "repository": "google/siglip2-base-patch16-224",
        "revision": "75de2d55ec2d0b4efc50b3e9ad70dba96a7b2fa2",
        "sha256": "612923381c76ec5a9bed335d1c48827e3f2e506ac31b044b63b2031fadee6a0b",
    },
    "siglip2-b16-256": {
        "repository": "google/siglip2-base-patch16-256",
        "revision": "3f9f96cb90da5dbc758b01813f2f6f1aee24c1ab",
        "sha256": "6125cacc01fa93bdc98a0c5101cefcd69b2ed1f8ab4f38d86f4ad5984f5dc863",
    },
    "siglip2-b32-256": {
        "repository": "google/siglip2-base-patch32-256",
        "revision": "94dffa8cb1179de3e03f091dbc3917e5d5a9ae84",
        "sha256": "7d241bb3becad218f211f480487f491df4f8c0a472ecf7afdec5615815a301f1",
    },
}
FILES = ("config.json", "model.safetensors", "tokenizer.json")


class ImageSide(torch.nn.Module):
    def __init__(self, model):
        super().__init__()
        self.model = model.vision_model

    def forward(self, images):
        return torch.nn.functional.normalize(self.model(pixel_values=images).pooler_output, dim=-1)


class TextSide(torch.nn.Module):
    """The text model without the table of tokens."""

    def __init__(self, model):
        super().__init__()
        self.model = model.text_model

    def forward(self, tokens):
        text = self.model
        hidden = tokens + text.embeddings.position_embedding.weight[None]
        for layer in text.encoder.layers:
            out = layer(hidden, attention_mask=None)
            hidden = out[0] if isinstance(out, tuple) else out
        # The model was trained to gather the meaning in the last place.
        return torch.nn.functional.normalize(
            text.head(text.final_layer_norm(hidden)[:, -1]), dim=-1
        )


# With 8 bits pictures differ too much and questions find 3 % less.
SHIPPED = {"image": "fp32", "text": "fp32"}


def digest(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def fetch(name, folder):
    spec = MODELS[name]
    folder = folder / spec["repository"].split("/")[1]
    folder.mkdir(parents=True, exist_ok=True)
    for file in FILES:
        target = folder / file
        if not target.exists():
            url = f"https://huggingface.co/{spec['repository']}/resolve/{spec['revision']}/{file}"
            part = target.with_suffix(".part")
            urllib.request.urlretrieve(url, part)
            part.rename(target)
    weights = digest(folder / "model.safetensors")
    if spec.get("sha256", weights) != weights:
        raise SystemExit(f"{name}: the weights have an unexpected checksum {weights}")
    print(f"{name}: weights {weights}")
    return folder


def export(module, example, file, names, facts):
    with torch.no_grad():
        expected = module(example).numpy()
        torch.onnx.export(
            module,
            (example,),
            file,
            input_names=[names[0]],
            output_names=[names[1]],
            dynamic_axes={name: {0: "n"} for name in names},
            opset_version=17,
            dynamo=False,
        )
    graph = onnx.load(file)
    onnx.helper.set_model_props(graph, {"nvr": json.dumps(facts)})
    onnx.checker.check_model(graph)
    onnx.save(graph, file)
    return graph, expected


def pieces(file, count):
    """All tokens with the order in which neighbours are joined to them."""
    tokenizer = json.loads(file.read_text(encoding="utf-8"))
    model = tokenizer["model"]
    vocabulary = model["vocab"]
    if model["type"] != "BPE" or not model["byte_fallback"] or model["ignore_merges"]:
        raise SystemExit("this way of splitting texts is not supported")
    if tokenizer["normalizer"] != {"type": "Replace", "pattern": {"String": " "}, "content": "\u2581"}:
        raise SystemExit("this way of preparing texts is not supported")
    order = {}
    for number, pair in enumerate(model["merges"]):
        first, second = pair if isinstance(pair, list) else pair.split(" ")
        order.setdefault(first + second, number)
    texts = {number: text for text, number in vocabulary.items()}
    if sorted(texts) != list(range(count)):
        raise SystemExit("the vocabulary has holes")
    entries = []
    for number in range(count):
        text = texts[number].encode()
        entries.append(struct.pack("<IH", order.get(texts[number], 0xFFFFFFFF), len(text)) + text)
    return b"".join(entries)


def ship(out, name, folder):
    folder.mkdir(parents=True, exist_ok=True)
    for side, kind in SHIPPED.items():
        graph = onnx.load(out / f"{name}-{side}-{kind}.onnx")
        # Weights in a file of their own are not copied through memory, which saves up to 40 % of it.
        onnx.save(
            graph, folder / f"{side}.onnx", save_as_external_data=True, location=f"{side}.bin", size_threshold=1024
        )
    for file in ("tokens.bin", "pieces.bin"):
        shutil.copy(out / f"{name}-{file}", folder / file)
    # The weights would be readable for their owner only.
    for file in folder.iterdir():
        file.chmod(0o644)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("name", choices=MODELS)
    parser.add_argument("--cache", type=pathlib.Path, default=pathlib.Path("/cache"))
    parser.add_argument("--out", type=pathlib.Path, default=pathlib.Path("/out"))
    parser.add_argument("--ship", type=pathlib.Path, help="folder for what `nvr` needs, made in addition")
    args = parser.parse_args()

    source = fetch(args.name, args.cache)
    model = AutoModel.from_pretrained(source, attn_implementation="eager").eval()
    table = model.text_model.embeddings.token_embedding.weight.detach().numpy()
    size = model.config.vision_config.image_size
    length = model.config.text_config.max_position_embeddings
    facts = {
        "model": args.name,
        "source": "{repository}@{revision}".format(**MODELS[args.name]),
        "licence": "Apache-2.0",
        "width": table.shape[1],
    }
    scale = numpy.maximum(abs(table).max(axis=1, keepdims=True) / 127, 1e-12).astype("<f4")
    small = numpy.round(table / scale).astype(numpy.int8)
    rows = numpy.concatenate([scale.view(numpy.int8), small], axis=1)
    rows.tofile(args.out / f"{args.name}-tokens.bin")
    (args.out / f"{args.name}-pieces.bin").write_bytes(pieces(source / "tokenizer.json", table.shape[0]))

    torch.manual_seed(1)
    images = torch.rand(2, 3, size, size) * 2 - 1
    ids = torch.randint(5, table.shape[0], (2, length))
    tokens = torch.from_numpy(table[ids.numpy()].copy())
    sides = {
        "image": (ImageSide(model), images, "images", {"size": size, "mean": [0.5] * 3, "deviation": [0.5] * 3}),
        "text": (
            TextSide(model),
            tokens,
            "tokens",
            {"length": length, "tokens": table.shape[0], "end": 1, "padding": 0},
        ),
    }
    for side, (module, example, given, more) in sides.items():
        full = args.out / f"{args.name}-{side}-fp32.onnx"
        graph, expected = export(module, example, full, (given, "vectors"), facts | more)
        half = convert_float_to_float16(graph, keep_io_types=True)
        onnx.save(half, args.out / f"{args.name}-{side}-fp16.onnx")
        small = args.out / f"{args.name}-{side}-int8.onnx"
        # Without the reduced range, sums overflow on processors without VNNI.
        quantize_dynamic(full, small, weight_type=QuantType.QInt8, per_channel=True, reduce_range=True)
        quantized = onnx.load(small)
        onnx.helper.set_model_props(quantized, {"nvr": json.dumps(facts | more)})
        onnx.save(quantized, small)
        if side == "text":
            with torch.no_grad():
                whole = model.text_model(input_ids=ids).pooler_output
            whole = torch.nn.functional.normalize(whole, dim=-1).numpy()
            print(f"text without its table: largest difference {abs(whole - expected).max():.1e}")
        three = torch.cat([example, example[:1]]).numpy()
        for file in sorted(args.out.glob(f"{args.name}-{side}-*.onnx")):
            session = onnxruntime.InferenceSession(file, providers=["CPUExecutionProvider"])
            (got,) = session.run(None, {given: three})
            alike = (got[:2] * expected).sum(axis=1).min()
            print(f"{file.name}: {file.stat().st_size >> 20} MB, {got.shape}, likeness {alike:.5f}")
            print(f"  sha256 {digest(file)}")
    if args.ship:
        ship(args.out, args.name, args.ship)


main()
