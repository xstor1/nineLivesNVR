# Reading number plates and recognising faces

23 December 2026, i5-10600, on the processor with 2 threads. Measured with the program itself
(`cargo run --release -p recognise --example measure`) on published pictures. **Number plates were not measured on
security cameras**, so nothing here says how often reading works at night, in rain or from a steep angle.

## Number plates

108 photographs of European cars from the [benchmark of OpenALPR](https://github.com/openalpr/benchmarks) (`endtoend/eu`).
The pictures are only used for measuring and are not part of this repository.

| Finding the plate | Reading it | exactly right | time for each picture |
|---|---|---|---|
| **RT-DETRv2-R18** | **cct-xs v2** | **108 of 108** | **0.5 s** |

- O and 0, and I and 1, count as the same. On many plates they are, and searching treats them so as well. Without this
  rule 101 of 108 were right in a trial in Python, which cut the plates out a little differently.
- In that trial the larger reader cct-s v2 was right in 100 and needed 24 ms instead of 3 ms. A detector with R50 found
  the same plates in twice the time. Neither is worth it.

## Faces

Half of the pairs of [Labelled Faces in the Wild](https://vis-www.cs.umass.edu/lfw/) that are used for reporting results,
3000 pairs: do both pictures show the same person? One picture is known, as if somebody had given it a name.

| | |
|---|---|
| the same person was recognised | 1440 of 1500, 96.0 % |
| somebody else was taken for them | 0 of 1500 |

The limit of 0.4 for the likeness was chosen on these pictures in the trial in Python, so the result is a little
flattered. There, pictures were also made smaller, to see how large a face has to be:

| height of the face | 123 px | 62 px | 44 px | 31 px | 23 px |
|---|---|---|---|---|---|
| recognised | 92.8 % | 93.8 % | 93.0 % | 87.1 % | 65.4 % |

Nobody was mixed up at any size. So faces below 30 pixels are left out. That trial used other pairs and its own way of
cutting out faces, which is why 123 pixels give less than the table above.

These are photographs of well-known people, mostly from the front. A camera under the roof sees the top of a head.

### On security cameras

At first a face belonged to the person with the most similar single picture. That worked badly on real cameras, so it is
now compared with the average of all pictures of a person. The second person has to be less similar by 0.1 instead of 0.04,
and a face with a quality below 0.5 gets no name. The limit of 0.4 stayed.

| | the most similar picture | the average |
|---|---|---|
| 26 faces of two people from one home: right name | 5 | 9 |
| wrong name | 1 | 0 |
| no name | 20 | 17 |
| strangers in a hall, MEVA clips, 137 faces: got a name | 31 | 5 |
| strangers in a doorway, ChokePoint, 1799 faces | 8 | 0 |
| strangers, photographs made as poor as those of cameras, 1595 faces | 4 | 2 |

The 26 faces had been named by hand, and each was compared with the 25 others. The strangers were compared with these two
people. What this does not show:

- The rule was chosen on the same faces. Two people and one home are few.
- The 137 faces are only some people, seen many times from far away and from the side. They were much harder than the
  others. The name of a stranger stays possible.
- On ChokePoint, where 25 people walk towards the camera, 98.5 % were recognised with three pictures, and 0.5 % of the
  strangers got a name. The most similar picture gave 98.8 % and 0.8 %, so the average helps where pictures are poor.
- The faces of ChokePoint went through the same models, but not through this program.

After the change, 87 other faces of the same two people from the same home were looked at. Who they are was judged by eye by
the coding agent that made the change, not by the people themselves. Three of them are a cat or an arm.

| | the most similar picture | the average |
|---|---|---|
| right name | 47 | 34 |
| wrong name | 16 | 5 |
| no name | 24 | 48 |

So there are fewer names, and those that are given are right in 87 instead of 75 of 100 cases. Taking away what all faces
have in common gave 32 right, 5 wrong and 3 instead of 5 strangers, which is not worth another file.

**More pictures help.** All faces of this home together, compared only with those at least half an hour apart:

| clear pictures of each person | 3 | 5 | 9 | 15 | 25 |
|---|---|---|---|---|---|
| right name | 22 % | 28 % | 34 % | 39 % | 44 % |
| wrong name | 5 % | 6 % | 6 % | 7 % | 7 % |

These trials were made in Python with the numbers that the program had stored. The scripts are not in the repository,
because the faces are private.

The [ChokePoint dataset](https://zenodo.org/records/815657) is CC BY-NC 4.0 and was used for measuring only.

## In an installation

Five simulated cameras (four 4K, one Full HD), on which a car or a person passes every few seconds:

| | processor, threads | memory of `analyze` |
|---|---|---|
| neither | 0.41 | 2.03 GB |
| faces | 0.43 | 2.12 GB |
| number plates | 1.12 | 2.26 GB |
| both | 0.89 | 2.39 GB |

Ten seconds each, so only the order of magnitude counts. The work is limited to half of the time on two threads,
which is one thread at most, however many events there are. No graphics memory is needed, only the decoder of the card
for a moment. A photograph of a car with its plate and photographs of two people were played by a simulated camera: the
plate was read, and the person was recognised by other photographs than the one shown.
