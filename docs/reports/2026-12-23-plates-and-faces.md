# Reading number plates and recognising faces

23 December 2026, i5-10600, on the processor with 2 threads. Measured with the program itself
(`cargo run --release -p recognise --example measure`) on published pictures. **No pictures of security cameras were
measured**, so nothing here says how often it works at night, in rain or from a steep angle.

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
