# 0016: Number plates and faces

Status: proposed, 2026-12-23

## Decision

**Off unless somebody switches it on**, for each of the two, and each camera can be left out. Everything runs on the
computer itself. Only people whom somebody adds on the web get a name.

**Events are looked at afterwards, in the recording.** The detection works with the small stream, where a plate has ten
pixels. Decoding all cameras in full size only to wait for a car would cost more than everything else together. So up to
six promising moments of an event are cut out of the recording: soon after it begins, because a car may stay for days,
and again after its end. The price is that a name comes some seconds late.

**On the processor**, with ONNX Runtime, in one thread of `nvr analyze` that rests as long as it works. It cannot delay
the detection, and graphics cards with little memory are no obstacle.

- A plate counts when two pictures give the same text or one is very sure. Plates are compared without the difference
  between O and 0, or I and 1, and a known plate is also recognised with one wrong letter if it has at least six
  and no other known plate fits as well.
- A face belongs to the most similar person, if it is similar enough and clearly more so than to anybody else. Otherwise
  it has no name. A stranger who is called Anna is worse than Anna without a name.
- **A person is the average of their faces**, not the most similar one of them. Each face carries the light and the blur of
  its moment, and with every picture more strangers found one that suited them. The average keeps what the faces have in
  common. Poor faces of strangers still resemble everybody, so a face has to be at least half as clear as one that asks
  for a name. Weights by quality and [AuraFace](https://huggingface.co/fal/AuraFace-v1)
  (Apache-2.0, 249 MB) were tried and were not clearly better, see the [report](../reports/2026-12-23-plates-and-faces.md).
- **What all faces share is taken away** before comparing, and **the faces of one event are put together**. Two people of one
  home were so alike for the model that most new faces belonged to nobody. Alone the first had changed little, together
  they give 20 instead of 12 right names of 52, and fewer strangers get one ([report](../reports/2026-12-24-names-for-faces.md)).
  The first limit of 0.35 took the name from 204 of 530 older faces, so it is 0.25.
- **The name belongs to the one in the event.** A picture often shows two people. Only a face at the place of a head
  within the object counts, others who were seen at that moment are left out, and two similar faces give no name. The same
  holds for plates of cars that stand behind.
- An event that goes on is looked at again, but only at moments not seen yet.
- **A face without a name gets up to 11 more moments** once its event has ended, until it has one. Six had been the limit for
  all, to spare the processor. These looks need a likeness of 0.30 instead of 0.25, because with the same limit nearly twice as
  many unknown people got a name. In one home 28 instead of 22 of 52 people were recognised, 4 instead of 3 wrongly, with 40 %
  more pictures to look at ([report](../reports/2026-12-24-names-for-faces.md#more-looks-for-a-face-without-a-name)).
- **Names are kept apart from events**, in `known.db`, which only the web server writes. It holds pictures, not numbers,
  so another model needs no new ones. When a name is given or taken away, all faces of the past are compared again.
- **What somebody says about a face is not questioned.** The numbers come from the event itself. They were first computed
  again from the small picture, on which 14 of 65 faces were not found any more, so a face with a name kept asking for one.
  Once the event is deleted, only the picture is left, and one on which no face is found no longer helps.
- **Only clear faces ask for a name:** the model for comparing has to be certain that it is a face, and there has to be
  detail around the eyes and the mouth. Both limits were chosen by looking at 51 faces from one home, so they may have to
  change. The filter for unknown faces finds the others.
- **Somebody can delete a face**, because it is blurred or on a television. The web server notes the event in `known.db`, and
  the analysis, which alone writes the events, deletes the face and does not look for another one in this event.

## Models

| | chosen | licence |
|---|---|---|
| finding plates | [RT-DETRv2-R18](https://huggingface.co/Topurrra/rtdetr-license-plate-detection-onnx) | Apache-2.0, trained on Open Images |
| reading plates | [fast-plate-ocr](https://github.com/ankandrew/fast-plate-ocr) cct-xs v2 | MIT |
| finding faces | [YuNet](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet) 2023mar | MIT |
| comparing faces | [SFace](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface) 2021dec | Apache-2.0 |

Left out: the plate detector that belongs to fast-plate-ocr, because it was trained with a program under GPL-3.0 and its
author does not know whether that applies to the weights; everything from Ultralytics (AGPL-3.0); and InsightFace, whose
weights are not for commercial use.

**An open question:** OpenCV publishes SFace under Apache-2.0, but the collections of faces its paper names were made for
research, and one of them was withdrawn by its publisher. No model for comparing faces with a clean origin and a free
licence was found. This is one more reason why faces are off by default.

How well they work: [report](../reports/2026-12-23-plates-and-faces.md).

## Consequences

- The image grows by 120 MB, also for those who never use it.
- A camera that sees plates or faces only from far away or from above gives nothing. More resolution or another place
  helps, a larger model does not.
