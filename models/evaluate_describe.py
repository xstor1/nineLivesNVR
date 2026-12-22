"""Measures how well a language model checks detections.

Asks a server compatible with OpenAI the same way as nvr does. Half of the claims are true: an object that people
marked in COCO. The other half is false: something else that was marked, in a photograph without the claimed object.
Prints how many false claims the model rejects and how many true ones it rejects by mistake.
"""

import argparse
import base64
import io
import json
import pathlib
import random
import time
import urllib.request
import zipfile

from PIL import Image

CLAIMS = ["person", "car", "dog", "cat", "bicycle", "truck", "bird"]
# The words nvr uses, too.
SYSTEM = pathlib.Path(__file__).parent.parent / "crates/analyze/src/describe.txt"
SCHEMA = {
    "type": "object",
    "properties": {"description": {"type": "string", "maxLength": 300}, "confirmed": {"type": "boolean"}},
    "required": ["description", "confirmed"],
    "additionalProperties": False,
}


def jpeg(image, longest):
    image = image.copy()
    image.thumbnail((longest, longest))
    file = io.BytesIO()
    image.save(file, "JPEG", quality=80)
    return file.getvalue()


def ask(server, label, pictures):
    content = []
    for name, picture in pictures:
        content.append({"type": "text", "text": name})
        url = "data:image/jpeg;base64," + base64.b64encode(picture).decode()
        content.append({"type": "image_url", "image_url": {"url": url}})
    content.append({"type": "text", "text": f"The detector reports: {label}."})
    question = {
        "messages": [
            {"role": "system", "content": SYSTEM.read_text()},
            {"role": "user", "content": content},
        ],
        "temperature": 0,
        "max_tokens": 200,
        "response_format": {"type": "json_schema", "json_schema": {"name": "event", "strict": True, "schema": SCHEMA}},
        "chat_template_kwargs": {"enable_thinking": False},
    }
    request = urllib.request.Request(
        server + "/v1/chat/completions", json.dumps(question).encode(), {"Content-Type": "application/json"}
    )
    with urllib.request.urlopen(request, timeout=120) as answer:
        answer = json.load(answer)
    return json.loads(answer["choices"][0]["message"]["content"]), answer["usage"]


def around(box, width, height):
    """The box with a margin, as thumbnails of events have it."""
    x, y, w, h = box
    side = max(w, h) * 0.25 + 16
    return (max(0, x - side), max(0, y - side), min(width, x + w + side), min(height, y + h + side))


def claims(coco, count):
    data = json.loads((coco / "annotations/instances_val2017.json").read_text())
    names = {c["id"]: c["name"] for c in data["categories"]}
    files = {i["id"]: i for i in data["images"]}
    marked = {}
    for a in data["annotations"]:
        if not a["iscrowd"]:
            marked.setdefault(a["image_id"], []).append((names[a["category_id"]], a["bbox"]))
    chance = random.Random(1)
    order = sorted(marked)
    chance.shuffle(order)
    made = []
    for number, image in enumerate(order):
        if len(made) == count:
            break
        true = len(made) % 2 == 0
        label = CLAIMS[len(made) // 2 % len(CLAIMS)]
        big = [(n, b) for n, b in marked[image] if min(b[2:]) >= 30]
        present = any(n == label for n, _ in marked[image])
        if label in ("car", "truck"):
            present = present or any(n in ("car", "truck", "bus") for n, _ in marked[image])
        fits = [b for n, b in big if (n == label if true else not present)]
        if fits:
            made.append((true, label, files[image], chance.choice(fits)))
    return made


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("server")
    parser.add_argument("--coco", type=pathlib.Path)
    parser.add_argument("--count", type=int, default=140)
    parser.add_argument("--pictures", type=pathlib.Path, nargs="*", default=[], help="LABEL_NAME.jpg, only described")
    parser.add_argument("--show", type=int, default=0)
    args = parser.parse_args()
    times, wrong, seen, tokens = [], {True: 0, False: 0}, {True: 0, False: 0}, []
    if args.coco:
        with zipfile.ZipFile(args.coco / "val2017.zip") as archive:
            for true, label, file, box in claims(args.coco, args.count):
                image = Image.open(io.BytesIO(archive.read("val2017/" + file["file_name"]))).convert("RGB")
                near = jpeg(image.crop(around(box, *image.size)), 320)
                pictures = [("The object:", near), ("The whole view:", jpeg(image, 320))]
                started = time.monotonic()
                answer, usage = ask(args.server, label, pictures)
                times.append(time.monotonic() - started)
                tokens.append((usage["prompt_tokens"], usage["completion_tokens"]))
                seen[true] += 1
                wrong[true] += answer["confirmed"] != true
                if len(times) <= args.show:
                    print(f"{label:8} {true!s:5} {file['file_name']} {answer}")
        times.sort()
        print(f"false claims rejected: {seen[False] - wrong[False]} of {seen[False]}")
        print(f"true claims rejected:  {wrong[True]} of {seen[True]}")
        print(f"time: median {times[len(times) // 2]:.2f} s, 95 % within {times[len(times) * 95 // 100]:.2f} s")
        print(f"tokens: {sum(t[0] for t in tokens) // len(tokens)} in, {sum(t[1] for t in tokens) // len(tokens)} out")
    for picture in args.pictures:
        started = time.monotonic()
        answer, _ = ask(args.server, picture.name.split("_")[0], [("The object:", picture.read_bytes())])
        print(f"{picture.name} {time.monotonic() - started:.2f} s {answer}")


main()
