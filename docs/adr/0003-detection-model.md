# ADR 0003: Detection model

Status: accepted in M2, to be confirmed on recordings from the owner's cameras

**Decision:** D-FINE-S trained on COCO only, 640x640, exported to ONNX with 16-bit numbers. `Detector` is an
interface, so another model means another export and not another program.

**Licences decide first.** Ultralytics models are AGPL and excluded. So are the RF-DETR sizes Atto, Femto, Pico, XL
and 2XL (PML licence). Checkpoints trained on Objects365 may be subject to the terms of that dataset, according to
the README of D-FINE, so they are not used either, although they are more accurate.

**Measured** on an RTX 2060 Super with ONNX Runtime 1.26 and CUDA, pictures already on the card, a production
Frigate running beside it:

| | 2 pictures | 4 pictures | 8 pictures |
|---|---|---|---|
| 32 bits | 68/s | 84/s | 85/s |
| 16 bits | 144/s | 162/s | 159/s |

16 bits cost no accuracy: the average precision differs by at most 0.003 in every class, see
[the measurement](../reports/2026-12-22-coco.md).

**Other models can be chosen when the image is built** (`DETECTOR` in `.env`). Each says in its metadata how sure it has
to be, because the scores of RF-DETR are lower than those of D-FINE. On
the owner's cameras D-FINE-S took cats, boxes and even the digits of a caption for people, and RF-DETR mostly did not;
on COCO it is more precise, too ([the measurement](../reports/2026-12-23-models.md)). The server of the owner uses RF-DETR.

RF-DETR is **not the default**, because of the same question about data as above. Its weights are published under Apache-2.0
and their description names only COCO, but [the paper](https://arxiv.org/abs/2511.09554) says that it was pretrained on
Objects365. The owner has to decide whether a public project should ship it.

**Still open:** the owner sets the limit for precision and recall once there are annotations of their own cameras.
COCO has photographs, not pictures from cameras high on a wall at night.
