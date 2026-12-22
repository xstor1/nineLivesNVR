"""Measures how well a question finds its picture.

Uses Crossmodal-3600: 3600 photographs that people described, here in English.
`--data` holds `images.tgz` and `captions.jsonl` from
https://google.github.io/crossmodal-3600 and the `tokenizer.json` of the model. Every description is a question, and
the right answer is the one picture it was written for.
"""

import argparse
import io
import json
import pathlib
import resource
import tarfile
import time

import numpy
import onnxruntime
from PIL import Image
from tokenizers import Tokenizer


def session(file, provider):
    options = onnxruntime.SessionOptions()
    options.intra_op_num_threads = 4
    provider = {"cuda": "CUDAExecutionProvider", "cpu": "CPUExecutionProvider"}[provider]
    made = onnxruntime.InferenceSession(file, options, providers=[provider])
    if provider not in made.get_providers():
        raise SystemExit(f"{provider} is not available")
    return made, json.loads(made.get_modelmeta().custom_metadata_map.get("nvr", "{}"))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("models", type=pathlib.Path)
    parser.add_argument("name")
    parser.add_argument("--data", type=pathlib.Path, default=pathlib.Path("/data"))
    parser.add_argument("--image", default="fp16")
    parser.add_argument("--text", default="fp32")
    parser.add_argument("--on", default="cuda", choices=["cuda", "cpu"], help="where to run both")
    parser.add_argument("--part", type=int, default=1, help="use only every n-th picture")
    args = parser.parse_args()

    prefix = f"{args.models}/{args.name}"
    # Facts are kept in the full model; quantising drops them.
    _, about_images = session(f"{prefix}-image-fp32.onnx", "cpu")
    _, about_text = session(f"{prefix}-text-fp32.onnx", "cpu")
    look, _ = session(f"{prefix}-image-{args.image}.onnx", args.on)
    size, vectors, keys, spent = about_images["size"], [], [], 0.0
    with tarfile.open(args.data / "images.tgz") as archive:
        for number, member in enumerate(m for m in archive if m.name.endswith(".jpg")):
            if number % args.part:
                continue
            image = Image.open(io.BytesIO(archive.extractfile(member).read())).convert("RGB")
            image = image.resize((size, size), Image.Resampling.BILINEAR)
            image = numpy.asarray(image, numpy.float32).transpose(2, 0, 1) / 127.5 - 1
            started = time.monotonic()
            vectors.append(look.run(None, {"images": image[None]})[0][0])
            spent += time.monotonic() - started
            keys.append(pathlib.Path(member.name).stem)
    vectors = numpy.stack(vectors)
    print(f"{args.name} {args.image} on {args.on}: {len(keys)} pictures, {spent / len(keys) * 1000:.1f} ms each")

    tokenizer = Tokenizer.from_file(str(args.data / "tokenizer.json"))
    tokenizer.enable_truncation(about_text["length"])
    tokenizer.enable_padding(length=about_text["length"], pad_id=about_text["padding"])
    table = numpy.fromfile(f"{prefix}-tokens.bin", numpy.int8).reshape(-1, about_text["width"] + 4)
    read, _ = session(f"{prefix}-text-{args.text}.onnx", args.on)
    captions = {}
    for line in open(args.data / "captions.jsonl", encoding="utf-8"):
        entry = json.loads(line)
        captions[entry["image/key"]] = entry
    for change in (str, str.lower):
        questions, spent = [], 0.0
        for key in keys:
            question = change(captions[key]["en"]["caption"][0])
            started = time.monotonic()
            rows = numpy.array(table[tokenizer.encode(question).ids])
            tokens = rows[:, :4].copy().view("<f4") * rows[:, 4:]
            questions.append(read.run(None, {"tokens": tokens[None].astype("f4")})[0][0])
            spent += time.monotonic() - started
        likeness = numpy.stack(questions) @ vectors.T
        ranks = (likeness > likeness.diagonal()[:, None]).sum(axis=1)
        found = "  ".join(f"in first {n}: {(ranks < n).mean():.3f}" for n in (1, 5, 10))
        how = "as written" if change is str else "small letters"
        print(f"{how:13} {found}  {spent / len(keys) * 1000:.0f} ms per question")
    print(f"memory {resource.getrusage(resource.RUSAGE_SELF).ru_maxrss >> 10} MB at most")


main()
