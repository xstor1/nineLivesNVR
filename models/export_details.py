"""Prepares the models that read number plates and recognise faces, figures, cats and dogs.

All but the last one are published ready to use. This checks that they are the expected
files, gives them one form (one input with numbers from 0 to 255, always as
32-bit numbers) and writes into them what nvr has to know.

What was considered, and why these: docs/adr/0016-plates-and-faces.md and
docs/adr/0029-cats-and-dogs.md.
"""

import argparse
import hashlib
import json
import pathlib
import urllib.request

import numpy
import onnx
import onnxruntime
from onnx import TensorProto, helper, numpy_helper

HUB = "https://huggingface.co"
ZOO = "https://github.com/opencv/opencv_zoo/raw/48b10fa505aeb51fbd127fc60a5c660040e823b7/models"
MODELS = {
    "plate": {
        "url": f"{HUB}/Topurrra/rtdetr-license-plate-detection-onnx/resolve/"
        "aecb24a78e31cea03f59b83156d55dde84f20d94/plate_rtdetr.onnx",
        "sha256": "50f9bf9d7eaa97ade59063ba608107203d0575a84c0fb27e0ebf3bab6f594366",
        "licence": "Apache-2.0",
        "divide": 255.0,
    },
    "letters": {
        "url": "https://github.com/ankandrew/cnn-ocr-lp/releases/download/arg-plates/cct_xs_v2_global.onnx",
        "sha256": "8031afb5fdc6b4d80462c9d542f1284ebd2cfddf5dbacd62609848d7e2855f44",
        "licence": "MIT",
        "bytes": True,
        "alphabet": "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_",
    },
    "face": {
        "url": f"{ZOO}/face_detection_yunet/face_detection_yunet_2023mar.onnx",
        "sha256": "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
        "licence": "MIT",
    },
    "person": {
        "url": f"{ZOO}/face_recognition_sface/face_recognition_sface_2021dec.onnx",
        "sha256": "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
        "licence": "Apache-2.0",
    },
    "figure": {
        "url": f"{ZOO}/person_reid_youtureid/person_reid_youtu_2021nov.onnx",
        "sha256": "0579683334d4b9440221606dcb461656dd0dc64143b18f48faedaced9b4f580d",
        "licence": "Apache-2.0",
        "subtract": [0.485 * 255, 0.456 * 255, 0.406 * 255],
        "divide": [0.229 * 255, 0.224 * 255, 0.225 * 255],
    },
    "pet": {
        "url": f"{HUB}/AvitoTech/DINO-v2-small-for-animal-identification/resolve/"
        "a3ea88f20537d9c605da65894243ab68469db1bd/model.safetensors",
        "sha256": "059fb5e92a93485c243da7bf4e2ad17b4bd790d3379a6615326e79bae554a1be",
        "licence": "Apache-2.0",
        "weights": True,
        "subtract": [0.485 * 255, 0.456 * 255, 0.406 * 255],
        "divide": [0.229 * 255, 0.224 * 255, 0.225 * 255],
    },
}


def fetch(name, folder):
    spec = MODELS[name]
    folder.mkdir(parents=True, exist_ok=True)
    target = folder / f"{name}.{'safetensors' if 'weights' in spec else 'onnx'}"
    if not target.exists():
        part = target.with_suffix(".part")
        urllib.request.urlretrieve(spec["url"], part)
        part.rename(target)
    digest = hashlib.sha256(target.read_bytes()).hexdigest()
    if digest != spec["sha256"]:
        raise SystemExit(f"{name}: unexpected checksum {digest}")
    return target


def from_weights(file):
    """The published weights of a DINOv2-small as a graph for pictures of 224 x 224 pixels."""
    import torch
    from safetensors.torch import load_file
    from transformers import Dinov2Config, Dinov2Model

    config = Dinov2Config(hidden_size=384, num_attention_heads=6, image_size=518, patch_size=14)
    # This way the names of an older version of the library are understood.
    inner, told = Dinov2Model.from_pretrained(None, config=config, state_dict=load_file(file), output_loading_info=True)
    if any(told.values()):
        raise SystemExit(f"{file.name}: these are other weights than expected: {told}")
    inner.eval()
    picture = torch.randn(1, 3, 224, 224)
    want = inner(picture).last_hidden_state[:, 0].detach().numpy()
    # The places of the parts are worked out once, for this size.
    places = inner.embeddings
    fitting = places.interpolate_pos_encoding(torch.zeros(1, 257, 384), 224, 224)
    places.position_embeddings = torch.nn.Parameter(fitting)
    places.interpolate_pos_encoding = lambda *_: places.position_embeddings

    class Numbers(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.inner = inner

        def forward(self, picture):
            return self.inner(picture).last_hidden_state[:, 0]

    target = file.with_suffix(".onnx")
    torch.onnx.export(
        Numbers(), (picture,), target, input_names=["pixels"], output_names=["numbers"], opset_version=17, dynamo=False
    )
    session = onnxruntime.InferenceSession(target, providers=["CPUExecutionProvider"])
    worst = float(numpy.abs(session.run(None, {"pixels": picture.numpy()})[0] - want).max())
    if worst > 1e-3:
        raise SystemExit(f"{file.name}: the result changed by {worst}")
    return target


def by_colour(numbers):
    """One number for everything, or one for each of the three colours."""
    numbers = numpy.array(numbers, numpy.float32)
    return numbers.reshape(3, 1, 1) if numbers.ndim else numbers


def prepared(name, file):
    """The model with a new first step, and with facts."""
    spec = MODELS[name]
    model = onnx.load(file)
    graph = model.graph
    known = {i.name for i in graph.initializer}
    (entry,) = [i for i in graph.input if i.name not in known]
    old = entry.name
    # Weights listed as inputs, too, cannot be worked into the graph.
    for extra in [i for i in graph.input if i.name in known]:
        graph.input.remove(extra)
    if "divide" in spec or "bytes" in spec:
        for node in graph.node:
            node.input[:] = ["inner" if i == old else i for i in node.input]
        if "bytes" in spec:
            step = helper.make_node("Cast", ["picture"], ["inner"], to=TensorProto.UINT8)
        else:
            graph.initializer.append(numpy_helper.from_array(by_colour(spec["divide"]), "divide"))
            step = helper.make_node("Div", ["picture", "divide"], ["inner"])
        graph.node.insert(0, step)
        if "subtract" in spec:
            graph.initializer.append(numpy_helper.from_array(by_colour(spec["subtract"]), "subtract"))
            step.input[0] = graph.node[0].input[0] = "shifted"
            graph.node.insert(0, helper.make_node("Sub", ["picture", "subtract"], ["shifted"]))
        entry.name = "picture"
        entry.type.tensor_type.elem_type = TensorProto.FLOAT
    facts = {
        "model": name,
        "source": spec["url"],
        "licence": spec["licence"],
        "input": [d.dim_value or 1 for d in entry.type.tensor_type.shape.dim],
        "outputs": [o.name for o in graph.output],
    }
    if "alphabet" in spec:
        facts["alphabet"] = spec["alphabet"]
    helper.set_model_props(model, {"nvr": json.dumps(facts)})
    onnx.checker.check_model(model)
    return model, facts, old


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cache", type=pathlib.Path, default=pathlib.Path("/cache/details"))
    parser.add_argument("--ship", type=pathlib.Path, required=True)
    args = parser.parse_args()
    args.ship.mkdir(parents=True, exist_ok=True)
    for name in MODELS:
        source = fetch(name, args.cache)
        if "weights" in MODELS[name]:
            source = from_weights(source)
        model, facts, old = prepared(name, source)
        target = args.ship / f"{name}.onnx"
        onnx.save(model, target)
        picture = numpy.random.default_rng(1).integers(0, 256, facts["input"]).astype(numpy.float32)
        before = onnxruntime.InferenceSession(source, providers=["CPUExecutionProvider"])
        after = onnxruntime.InferenceSession(target, providers=["CPUExecutionProvider"])
        spec = MODELS[name]
        plain = picture.astype(numpy.uint8) if "bytes" in spec else (picture - by_colour(spec.get("subtract", 0.0))) / by_colour(
            spec.get("divide", 1.0)
        )
        want = before.run(None, {old: plain.astype(numpy.uint8 if "bytes" in spec else numpy.float32)})
        got = after.run(None, {after.get_inputs()[0].name: picture})
        worst = max(float(numpy.abs(a - b).max()) for a, b in zip(got, want))
        if worst > 1e-3:
            raise SystemExit(f"{name}: the result changed by {worst}")
        shapes = ", ".join(f"{n} {list(g.shape)}" for n, g in zip(facts["outputs"], got))
        print(f"{name}: {facts['input']} -> {shapes}")


main()
