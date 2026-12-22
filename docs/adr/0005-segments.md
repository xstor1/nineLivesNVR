# ADR 0005: Recording segments

Status: proposed, decided in M1

**Direction:** fragmented MP4, with fragments flushed every 1 to 2 seconds regardless of keyframes.

Real cameras in "smart codec" modes may send keyframes minutes apart. On the reference machine two
cameras produced Frigate segments of up to several minutes for that reason. If data only reached the
disk at keyframes, a crash could lose minutes instead of the required 10 seconds.
