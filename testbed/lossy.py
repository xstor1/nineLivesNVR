#!/usr/bin/env python3
"""Stands between a camera and nvr and loses each keyframe but the first of a
connection, as a real camera did whose network could not take large pictures.

    lossy.py LISTEN_PORT CAMERA_HOST CAMERA_PORT

Works with RTP over the RTSP connection (TCP) and H.264. Only for tests."""

import socket
import struct
import sys
import threading


def pump(source, target):
    """Passes on what nvr sends."""
    try:
        while data := source.recv(65536):
            target.sendall(data)
    except OSError:
        pass
    finally:
        target.close()


def is_key(payload):
    kind = payload[0] & 31
    if kind == 28:  # a part of a larger unit
        kind = payload[1] & 31
    return kind == 5


def serve(client, camera):
    camera = socket.create_connection(camera, 10)
    threading.Thread(target=pump, args=(client, camera), daemon=True).start()
    stream = camera.makefile("rb")
    first = None  # timestamp of the first keyframe
    lost = 0
    try:
        while start := stream.read(1):
            if start != b"$":  # an answer in text
                line = start + stream.readline()
                client.sendall(line)
                continue
            head = stream.read(3)
            channel, length = struct.unpack(">BH", head)
            packet = stream.read(length)
            if channel == 0 and length > 14:
                offset = 12 + 4 * (packet[0] & 15)
                time = packet[4:8]
                if is_key(packet[offset:]):
                    first = first or time
                    if time != first:
                        lost += 1
                        continue
            client.sendall(start + head + packet)
    except OSError:
        pass
    finally:
        print(f"connection ended, {lost} packets lost", flush=True)
        client.close()
        camera.close()


def main():
    port, host, camera_port = int(sys.argv[1]), sys.argv[2], int(sys.argv[3])
    with socket.create_server(("127.0.0.1", port)) as server:
        while True:
            client, _ = server.accept()
            threading.Thread(target=serve, args=(client, (host, camera_port)), daemon=True).start()


if __name__ == "__main__":
    main()
