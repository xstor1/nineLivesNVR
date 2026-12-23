"""Measures detection models on COCO val2017, whose boxes were drawn by people.

Takes the files `annotations/instances_val2017.json` and `val2017.zip` in
`--data`. Prints the usual average precision and what a user meets: precision
and recall with the threshold that nvr uses.
"""

import argparse
import io
import json
import pathlib
import queue
import threading
import time
import zipfile

import numpy
import onnxruntime
from PIL import Image
from pycocotools.coco import COCO
from pycocotools.cocoeval import COCOeval

BATCH = 4


def pictures(archive, names, facts, out):
    """Prepares every batch the way nvr does: stretched, RGB, normalised."""
    size = facts["size"]
    mean, deviation = (
        numpy.array(facts[k], numpy.float32)[:, None, None] for k in ("mean", "deviation")
    )
    with zipfile.ZipFile(archive) as files:
        for start in range(0, len(names), BATCH):
            batch, shapes = [], []
            for _, name in names[start : start + BATCH]:
                image = Image.open(io.BytesIO(files.read(f"val2017/{name}"))).convert("RGB")
                shapes.append(image.size)
                image = image.resize((size, size), Image.Resampling.BILINEAR)
                values = numpy.asarray(image, numpy.float32).transpose(2, 0, 1) / 255
                batch.append((values - mean) / deviation)
            out.put((names[start : start + BATCH], numpy.stack(batch), shapes))
    out.put(None)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("model", type=pathlib.Path)
    parser.add_argument("--data", type=pathlib.Path, default=pathlib.Path("/data"))
    parser.add_argument("--threshold", type=float, default=0.6)
    parser.add_argument("--part", type=int, default=1, help="use only every n-th picture")
    args = parser.parse_args()

    providers = [("CUDAExecutionProvider", {"arena_extend_strategy": "kSameAsRequested"})]
    session = onnxruntime.InferenceSession(args.model, providers=providers)
    if "CUDAExecutionProvider" not in session.get_providers():
        raise SystemExit("the graphics card is not available")
    facts = json.loads(session.get_modelmeta().custom_metadata_map["nvr"])
    truth = COCO(args.data / "annotations/instances_val2017.json")
    numbers = {c["name"]: c["id"] for c in truth.loadCats(truth.getCatIds())}
    classes = [numbers[name] for name in facts["classes"]]
    names = sorted((i["id"], i["file_name"]) for i in truth.imgs.values())[:: args.part]

    ready = queue.Queue(16)
    work = (args.data / "val2017.zip", names, facts, ready)
    threading.Thread(target=pictures, args=work, daemon=True).start()
    found, started = [], time.monotonic()
    while (item := ready.get()) is not None:
        ids, batch, shapes = item
        scores, boxes = session.run(None, {"images": batch})
        for (image, _), (width, height), score, box in zip(ids, shapes, scores, boxes):
            for place, number in numpy.argwhere(score > 0.01):
                x, y, w, h = (box[place] * [width, height, width, height]).tolist()
                found.append(
                    {
                        "image_id": image,
                        "category_id": classes[number],
                        "bbox": [x - w / 2, y - h / 2, w, h],
                        "score": float(score[place, number]),
                    }
                )
    print(f"{args.model.name}: {len(names)} pictures in {time.monotonic() - started:.0f} s")

    results = truth.loadRes(found)
    print("class          AP   AP50   precision  recall  of them  medium+large recall")
    for name, number in zip(facts["classes"], classes):
        test = COCOeval(truth, results, "bbox")
        test.params.imgIds = [i for i, _ in names]
        test.params.catIds = [number]
        test.evaluate()
        test.accumulate()
        precision = test.eval["precision"][:, :, 0, 0, 2]
        if (precision > -1).any():
            ap, ap50 = precision[precision > -1].mean(), precision[0].mean()
        # Matches at half overlap, counted at the threshold.
        right = wrong = total = 0
        big = big_total = 0
        for entry in test.evalImgs[: len(names)]:
            if entry is None:
                continue
            sure = numpy.array(entry["dtScores"]) >= args.threshold
            ignored = entry["dtIgnore"][0].astype(bool)
            matched = entry["dtMatches"][0] > 0
            right += int((sure & matched & ~ignored).sum())
            wrong += int((sure & ~matched & ~ignored).sum())
            counted = ~numpy.array(entry["gtIgnore"], bool)
            total += int(counted.sum())
            hits = set(entry["dtMatches"][0][sure & ~ignored].astype(int)) - {0}
            for identity, counts in zip(entry["gtIds"], counted):
                if counts and truth.anns[identity]["area"] >= 32**2:
                    big_total += 1
                    big += identity in hits
        print(
            f"{name:12} {ap:.3f}  {ap50:.3f}   {right / max(right + wrong, 1):8.3f}"
            f"  {right / max(total, 1):6.3f}  {total:7}  {big / max(big_total, 1):.3f}"
        )


main()
