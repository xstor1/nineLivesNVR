"""Turns a published detection model into the ONNX file that `nvr analyze` loads.

The result takes `images` [n, 3, size, size], already normalised, and gives
`scores` [n, q, classes] from 0 to 1 and `boxes` [n, q, 4] as centre and size
relative to the picture. Everything else nvr has to know is in the metadata.
"""

import argparse
import hashlib
import json
import pathlib
import urllib.request

import numpy
import onnx
import onnxruntime
import torch
from onnxruntime.transformers.float16 import convert_float_to_float16
from transformers import AutoModelForObjectDetection

# Those of D-FINE were trained on COCO only; the ones pretrained on Objects365
# are not cleared for commercial use according to their authors. RF-DETR is
# published under Apache-2.0, but its paper says that it was pretrained on
# Objects365. That is why it is not the default, see ADR 0003.
SIZE = 640
MODELS = {
    "dfine-s": {
        "repository": "ustc-community/dfine-small-coco",
        "revision": "f79e65b5fbb33ceb9d3ebba042955d7410c608f8",
        "sha256": "a144baff3a27bfd538fe37b11fa8d4fca5744b8c054b5301e7c699a1379cd18f",
    },
    "dfine-n": {
        "repository": "ustc-community/dfine-nano-coco",
        "revision": "066438d3d8f0da137a37b38fdf3368fd4afceced",
        "sha256": "19e06bdc873da819920a8d373b879721a5b9759d822f8213220bb09abbdab58b",
    },
    "dfine-m": {
        "repository": "ustc-community/dfine-medium-coco",
        "revision": "4ab9f5e466432f4fcf9a9a023da6aa5ecc9c9829",
        "sha256": "5a53154fb87af91ad1ca3081599f21423a5681c46b613e15f2ff556837b02634",
    },
    "dfine-l": {
        "repository": "ustc-community/dfine-large-coco",
        "revision": "aa8f8211545e4cff5adf52ea512f9ac74a9824ec",
        "sha256": "4e9d77ba937ab6eb8537b183c1c05372262daaa552e7682d721417042e24a8dc",
    },
    "rfdetr-s": {
        "repository": "Roboflow/rf-detr-small",
        "revision": "3bdc465063270f99769da5a1b4c00c68bd2d439d",
        "sha256": "2bfab2fa5f5fcc4870e756c8dc8d2d5acca3a68ffcc0f7e84972661873eb5a1d",
    },
    "rfdetr-m": {
        "repository": "Roboflow/rf-detr-medium",
        "revision": "1b5b672408f86dd38e05dd3cf3f2e0834e545a59",
        "sha256": "e52098adc46969794fbdd16e0548a62b81ba0c0f4b14392676edba50be9a69f6",
    },
    "rfdetr-l": {
        "repository": "Roboflow/rf-detr-large",
        "revision": "f62f7dd5252b61097cbace33886045816dadbde9",
        "sha256": "1ec604598aea748627eb5755a9989f3c80839fc7fb977a91bfba107ee76fcd7d",
    },
}
# Side of the square picture that a model was trained with; all others take 640.
SIZES = {"rfdetr-s": 512, "rfdetr-m": 576, "rfdetr-l": 704}
CLASSES = [
    *("person", "bicycle", "car", "motorcycle", "cat", "dog"),
    *("truck", "bus", "bird", "horse", "cow", "sheep", "bear"),
]


class Reduced(torch.nn.Module):
    """Only the classes nvr knows, as probabilities."""

    def __init__(self, model):
        super().__init__()
        self.model = model
        labels = {name.lower(): number for number, name in model.config.id2label.items()}
        labels["motorcycle"] = labels.get("motorcycle", labels.get("motorbike"))
        self.register_buffer("wanted", torch.tensor([labels[name] for name in CLASSES]))

    def forward(self, images):
        out = self.model(pixel_values=images)
        return out.logits.index_select(2, self.wanted).sigmoid(), out.pred_boxes


def fetch(name, folder):
    spec = MODELS[name]
    folder = folder / name
    folder.mkdir(parents=True, exist_ok=True)
    for file in ("config.json", "model.safetensors"):
        target = folder / file
        if not target.exists():
            url = f"https://huggingface.co/{spec['repository']}/resolve/{spec['revision']}/{file}"
            part = target.with_suffix(".part")
            urllib.request.urlretrieve(url, part)
            part.rename(target)
    digest = hashlib.sha256((folder / "model.safetensors").read_bytes()).hexdigest()
    if spec["sha256"] != digest:
        raise SystemExit(f"{name}: the weights have an unexpected checksum {digest}")
    return folder


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("name", choices=MODELS)
    parser.add_argument("--cache", type=pathlib.Path, default=pathlib.Path("/cache"))
    parser.add_argument("--out", type=pathlib.Path, default=pathlib.Path("/out"))
    args = parser.parse_args()

    source = fetch(args.name, args.cache)
    model = AutoModelForObjectDetection.from_pretrained(source, attn_implementation="eager")
    model = Reduced(model.eval())
    size = SIZES.get(args.name, SIZE)
    # RF-DETR wants colours as in ImageNet, D-FINE from 0 to 1.
    imagenet = args.name.startswith("rfdetr")
    for part in model.modules():
        if hasattr(part, "interpolate_pos_encoding"):
            # The table fits the size. While exporting it would be resized
            # nevertheless, with an operation that ONNX does not have.
            if part.position_embeddings.shape[1] != (size // part.patch_size) ** 2 + 1:
                raise SystemExit("the size does not fit the weights")
            part.interpolate_pos_encoding = lambda *_, table=part.position_embeddings: table
    torch.manual_seed(1)
    example = torch.rand(2, 3, size, size)
    full = args.out / f"{args.name}-fp32.onnx"
    with torch.no_grad():
        expected = [t.numpy() for t in model(example)]
        torch.onnx.export(
            model,
            (example,),
            full,
            input_names=["images"],
            output_names=["scores", "boxes"],
            dynamic_axes={name: {0: "n"} for name in ("images", "scores", "boxes")},
            # 16 loses GridSample precision in half floats, and the CUDA
            # provider of ONNX Runtime 1.26 has GridSample only up to 19.
            opset_version=17,
            dynamo=False,
        )

    graph = onnx.load(full)
    facts = {
        "model": args.name,
        "source": "{repository}@{revision}".format(**MODELS[args.name]),
        "licence": "Apache-2.0",
        "size": size,
        "classes": CLASSES,
        "mean": [0.485, 0.456, 0.406] if imagenet else [0.0, 0.0, 0.0],
        "deviation": [0.229, 0.224, 0.225] if imagenet else [1.0, 1.0, 1.0],
        # What suits its scores, see docs/reports/2026-12-23-models.md.
        "min_score": 0.5 if args.name.startswith("rfdetr") else 0.6,
    }
    onnx.helper.set_model_props(graph, {"nvr": json.dumps(facts)})
    onnx.checker.check_model(graph)
    onnx.save(graph, full)

    # GridSample has no half-float version on CUDA and would move to the
    # processor. Inputs and outputs stay 32-bit.
    half = convert_float_to_float16(graph, keep_io_types=True, op_block_list=["GridSample"])
    onnx.save(half, args.out / f"{args.name}-fp16.onnx")

    # Another batch size than the exported one, to catch constants in the graph.
    three = torch.cat([example, example[:1]]).numpy()
    for file in sorted(args.out.glob(f"{args.name}-*.onnx")):
        session = onnxruntime.InferenceSession(file, providers=["CPUExecutionProvider"])
        scores, boxes = session.run(None, {"images": three})
        worst = [
            float(numpy.abs(got[:2] - want).max()) for got, want in zip((scores, boxes), expected)
        ]
        print(f"{file.name}: {scores.shape} {boxes.shape}, largest difference {worst}")
        print(f"  sha256 {hashlib.sha256(file.read_bytes()).hexdigest()}")


main()
