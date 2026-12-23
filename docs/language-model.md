# Which language model, and how to connect it

A language model looks at two pictures of every event, writes a sentence or two about it, and says what it sees. If that
is not what was detected, the event gets a question mark. Without a model everything else works the same.

> **A woman in a dark coat walks along a hallway with a white bag in her left hand.**

It does not chat, it needs no internet, and nothing leaves your computer. So it does not have to be big: models of twice
the size were slower here and [no better](reports/2026-12-23-second-opinion.md).

## Which one for my card

| Memory of the card | Model | In `.env` | Memory it takes | Wrong detections noticed |
|---|---|---|---|---|
| less than 4 GB | none | | | |
| 4 to 6 GB | Qwen3.5-2B | `DESCRIBER=small` | 2.3 GB | 16 of 21 |
| **8 GB and more** | **Qwen3-VL-4B** | `DESCRIBER=medium` | 4.3 GB | 20 of 21 |

Both come with the program, ready to use, with 4 bits and under Apache-2.0. The memory is without the detection, which takes
1 GB more. It was measured on an RTX 2060 Super, the only card tried so far. An answer takes about two seconds there.

## Example: the installation this program was made for

16 cameras in a home, an RTX 2060 Super with 8 GB, driver 550, 46 GB of memory and an Intel i5-10600. On the card run
RF-DETR Medium for the detection and Qwen3-VL-4B for the descriptions. Together they take 5.3 GB.

**A new installation.** `medium` is chosen by itself on a card with 8 GB, the detector is not:

```bash
curl -fsSL https://raw.githubusercontent.com/xstor1/nineLivesNVR/main/install.sh | bash -s -- --detector rfdetr-m --describer medium
```

Answer yes when it asks about the language model. The build downloads about 3 GB more for it.

**An installation that runs already.** In its directory:

1. Write into `.env`:

   ```bash
   COMPOSE_PROFILES=analyze,describe
   DETECTOR=rfdetr-m
   DESCRIBER=medium
   ```

2. Build and start. Recording goes on while it builds:

   ```bash
   docker compose build && docker compose up -d
   ```

3. On the web, open *Settings → Search and descriptions*, switch *Descriptions* on, enter `http://127.0.0.1:8081` and
   save. The same in `nvr.toml`, if nothing was changed on the web yet:

   ```toml
   [describe]
   server = "http://127.0.0.1:8081"
   ```

4. See whether the model is ready. It should answer `{"status":"ok"}`:

   ```bash
   curl http://127.0.0.1:8081/health
   ```

Walk past a camera. The sentence is below the event some seconds after you have left the picture. If the memory of the
card is not enough, set `DESCRIBER=small` and repeat step 2.

RF-DETR is more precise, but there is a [reason why it is not the default](adr/0003-detection-model.md).

## A model of your own

Any server works that speaks the protocol of OpenAI (`/v1/chat/completions`). The model has to

- **understand pictures**. With llama.cpp that is a second file, called `mmproj`;
- **not think aloud first**. An answer has room for 200 tokens, and thinking uses them up. Look for `Instruct` in the name;
- keep to a form in JSON (`response_format` with `json_schema`).

The address begins with `http://` and has no key, so use a server on this computer or in a network you trust. Leave `describe`
out of `COMPOSE_PROFILES`, otherwise the model of the program runs as well and takes memory. Only the first of these
examples was tried. **The other three are not tested**; they follow the documents of those programs.

### Another file for llama.cpp

Put the model and its `mmproj` into a directory `models` beside `compose.yaml`, here `my-model.gguf` and `my-eyes.gguf`.
Then write `compose.override.yaml` beside it and keep `describe` among the profiles:

```yaml
services:
  describe:
    volumes: ["./models:/own:ro"]
    command: ["--host", "127.0.0.1", "--port", "8081", "--model", "/own/my-model.gguf", "--mmproj", "/own/my-eyes.gguf",
              "--ctx-size", "4096", "--parallel", "1", "--cache-ram", "0", "--gpu-layers", "99", "--no-ui"]
```

```bash
docker compose up -d describe
```

### Ollama

```bash
ollama pull qwen3-vl:4b-instruct
```

```toml
[describe]
server = "http://127.0.0.1:11434"
model = "qwen3-vl:4b-instruct"     # Ollama has several, so the name is needed
```

Do not leave out `-instruct`: `qwen3-vl:4b` is the variant that thinks. For a small card there is
`qwen3-vl:2b-instruct`. Ollama frees the memory after five minutes without a question and loads the model again
for the next event. `OLLAMA_KEEP_ALIVE=-1` for its server keeps it loaded.

### Another computer with llama.cpp

```bash
docker run -d --gpus all -p 8081:8081 -v llama:/root/.cache ghcr.io/ggml-org/llama.cpp:server-cuda \
  -hf Qwen/Qwen3-VL-4B-Instruct-GGUF:Q4_K_M --host 0.0.0.0 --port 8081 --ctx-size 4096 --n-gpu-layers 99
```

```toml
[describe]
server = "http://192.168.1.20:8081"   # the address of that computer
```

Everybody in the network can use this server, and the pictures travel without encryption.

### vLLM

```bash
vllm serve Qwen/Qwen3-VL-4B-Instruct --port 8000 --max-model-len 4096
```

```toml
[describe]
server = "http://127.0.0.1:8000"
model = "Qwen/Qwen3-VL-4B-Instruct"
```

This is the model in full size, not with 4 bits. It needs a card with much more memory.

## Trying a server by hand

This asks almost the same as the program, with any `picture.jpg`:

```bash
printf '{"model":"MODEL","temperature":0,"max_tokens":200,"messages":[{"role":"user","content":[{"type":"text","text":"What is in the picture?"},{"type":"image_url","image_url":{"url":"data:image/jpeg;base64,%s"}}]}],"response_format":{"type":"json_schema","json_schema":{"name":"event","strict":true,"schema":{"type":"object","properties":{"description":{"type":"string"},"kind":{"type":"string","enum":["person","car","dog","cat","thing"]}},"required":["description","kind"],"additionalProperties":false}}}}' "$(base64 < picture.jpg | tr -d '\n')" |
  curl -s http://127.0.0.1:8081/v1/chat/completions -H 'Content-Type: application/json' -d @-
```

A good answer has `"content":"{\"description\": …, \"kind\": \"person\"}"`. If `content` is empty and there is a long
`reasoning`, the model thinks aloud and does not suit.

## When there are no descriptions

| | |
|---|---|
| *Settings* shows them on, but nothing comes | `docker compose logs --tail 20 analyze` says whether the server answers |
| "does not accept questions (404)" | The name of the model is wrong or missing |
| "the model did not keep to the form" | It thinks aloud or does not know `json_schema`. Take another one |
| `describe` starts again and again | `docker compose logs --tail 20 describe`. Mostly the card is full: take `small` |
| Descriptions come late | The newest events come first, and the model rests as long as it works, so that detection has the card |

To compare models on your own pictures: `models/evaluate_describe.py`.
