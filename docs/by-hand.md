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

To see at the bottom of the menu which version runs, write the commit into `.env` before the last command, also after each update:

```bash
sed -i '/^NVR_BUILD=/d' .env && echo "NVR_BUILD=$(git log -1 --format=%h)" >> .env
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
`https = true` in `[api]`. HTTPS with a name also allows to [log in with a passkey](guide.md#log-in-with-a-passkey).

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

This keeps settings and recordings, too. Afterwards write the new version into `.env` as above.

`docker compose exec record nvr status` tells how many cameras are being recorded, and fails if the recorder does not run.

`docker compose down` stops everything. Recordings, settings and databases stay in their directories until you delete
them. Databases are only ever brought forward. A version that changes one leaves a copy of it beside it, for example
`data/recorder.before-update.db`, and removes it after a week. To go back to the version before, stop everything, put these
copies in the place of the databases, delete the files ending in `-wal` and `-shm`, and start the older version. What was
found or named since then is not in the copies. Recordings are added again by themselves.

An older version refuses settings that came later, such as `code_key`, or `pets` once cats and dogs are switched on, and then it does not record. `docker compose logs record` names them. Take
them out of `nvr.toml`, `data/settings.toml` and `data/cameras.toml`.

The button for updates on the page needs `install.sh`: `./install.sh --page-updates`.

`install.sh` does this alone if no camera is recorded or the web does not answer after an update, but only if both worked
before.

## What is where

| | |
|---|---|
| `nvr.toml` | what you wrote. [nvr.example.toml](../nvr.example.toml) explains every setting |
| `data/cameras.toml`, `data/settings.toml` | what was changed on the web; they replace the same parts of `nvr.toml` |
| `data/models.env` | the models that `install.sh` was told to use, only for the copy below |
| `update/` | the script that updates when the page asks for it, and what it tells the page |
| `data/keys.json` | which other programs may ask; the keys themselves are not in it |
| `data/passkeys.json` | the public halves of [passkeys](guide.md#log-in-with-a-passkey), with which nobody can log in |
| `data/*.db` | index of recordings, events, names, bookmarks, copies, who did what. The index is rebuilt from the recordings if it is lost |
| recordings | ordinary MP4 files by camera and day |
| exports | parts you have saved, never deleted by the program |

A copy of `nvr.toml` and the most important of `data` is in `.backup` among the recordings. `install.sh` brings it back. By hand,
put `nvr.toml` beside `compose.yaml` and the rest into `data` before the first start.

To save the settings elsewhere, copy `nvr.toml`, `.env` and `data`. They contain the passwords of your cameras.
