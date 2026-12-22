# Status

**Milestone:** M0, test environment. In progress.

## Decisions

See [adr/](adr). ADR 0008 is accepted; the others are directions to be confirmed by measurement.

Proposed goals beyond the original limits, awaiting measurement: below 2 GB of VRAM and 4 GB of RAM for
the whole system without search and language models.

## Reference machine

i5-10600, 46 GB RAM, RTX 2060 Super, driver 550.163.01, Debian 13. It also runs a production Frigate
instance and other services, which must not be touched. Tests may use at most 1 TB on its recording disk.
Real cameras must not be contacted until the owner allows it.

Observed there: 16 cameras, 4K H.264, about 120 Mbit/s in total (1.3 TB per day). Two cameras send
keyframes up to minutes apart. H.265 used to show grey areas and was switched off.
