# Installing by hand

`install.sh` does all of this. By hand you need Docker 24 or newer with Compose.

```bash
git clone https://github.com/xstor1/nineLivesNVR.git ninelives && cd ninelives
mkdir -p data exports /path/to/a/big/disk/recordings
chmod 700 data exports /path/to/a/big/disk/recordings
cp nvr.example.toml nvr.toml && chmod 600 nvr.toml
```

In `nvr.toml` delete the example camera; cameras can be added on the web. Then write `.env`:

```bash
NVR_RECORDINGS=/path/to/a/big/disk/recordings
NVR_EXPORTS=./exports
NVR_UID=1000        # who owns these directories, see `id`
NVR_GID=1000
COMPOSE_PROFILES=   # analyze, or analyze,describe
```

```bash
docker compose build
docker compose run --rm record check
docker compose up -d
```

`check` names mistakes in the settings. The page is at <http://localhost:8080>.

## Opening it to other devices

The page listens on this computer only, and the program refuses any other address without a login:

```bash
docker compose run --rm record hash-password
```

```toml
[api]
listen = "0.0.0.0:8080"

[[api.user]]
name = "me"
password_hash = "..."   # what the command printed
```

The connection is not encrypted. To reach the page from the internet, use a VPN, or a reverse proxy with HTTPS and
`https = true` in `[api]`.

## Detection

You need an NVIDIA card, driver 550 or newer and the
[NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html).
Set `COMPOSE_PROFILES=analyze` in `.env`, then build and start again. The build downloads about 4 GB.

For [descriptions](guide.md#descriptions) set `COMPOSE_PROFILES=analyze,describe` and add to `nvr.toml`:

```toml
[describe]
server = "http://127.0.0.1:8081"
```

[Other models](guide.md#models-for-your-card) are chosen in `.env` as well. [An example from beginning to end](language-model.md)
also shows how to use Ollama or a server you have already.

## Updating and removing

```bash
git pull && docker compose build && docker compose up -d
```

`docker compose down` stops everything. Recordings, settings and databases stay in their directories until you delete
them. To go back to an older version, keep a copy of `data` from that time: databases are only ever brought forward.

## What is where

| | |
|---|---|
| `nvr.toml` | what you wrote. [nvr.example.toml](../nvr.example.toml) explains every setting |
| `data/cameras.toml`, `data/settings.toml` | what was changed on the web; they replace the same parts of `nvr.toml` |
| `data/*.db` | index of recordings, events, names. The index is rebuilt from the recordings if it is lost |
| recordings | ordinary MP4 files by camera and day |
| exports | parts you have saved, never deleted by the program |

To save the settings elsewhere, copy `nvr.toml`, `.env` and `data`. They contain the passwords of your cameras.
