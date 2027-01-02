# Run Piggy on a server

This guide is for a Linux server with systemd, such as Debian or Ubuntu. Piggy itself needs very little: about 15 MB of
memory, one file for the program and one directory for the data. To make a photo small enough for a network, or to turn
it upright, it needs 80 MB for a second or two, and up to 350 MB for the largest ones. The AI features need more, see
[step 5](#5-sign-in-to-claude-or-codex).

You need a domain name that points to the server, because browsers want HTTPS for an app that works offline. It can
be an address that only exists in your own network or VPN, as long as it has a certificate. But then agents on the
web, such as claude.ai, cannot reach the [MCP server](MCP.md).

## 1. Build and install the program

There are no ready-made downloads yet. [Build it](../README.md#build-and-run) on the server, or on another Linux
machine with the same processor architecture and the same or an older version of the distribution. It needs a C
compiler, and this guide uses `sqlite3` later (`sudo apt install build-essential sqlite3`). The result is a single file
with the web app inside:

```sh
sudo install -m 755 target/release/piggy /usr/local/bin/piggy
```

## 2. Start it as a service

Piggy gets a user of its own, whose home directory is `/var/lib/piggy`.

```sh
sudo useradd --system --home-dir /var/lib/piggy --shell /usr/sbin/nologin piggy
sudo install -m 644 deploy/piggy.service /etc/systemd/system/piggy.service
sudo systemctl edit piggy
```

The last command opens an editor for your own settings. Enter the address at which you will open Piggy:

```ini
[Service]
Environment=PIGGY_PUBLIC_URL=https://piggy.example.com
```

Then start it, and note the setup code that it prints:

```sh
sudo systemctl enable --now piggy
sudo journalctl -u piggy
```

[`deploy/piggy.service`](../deploy/piggy.service) lets Piggy write only to `/var/lib/piggy` and to temporary files of
its own, and takes away what it does not need. It listens only on `127.0.0.1:4747`, so nobody can reach it without the
proxy of the next step. The README lists [all settings](../README.md#build-and-run).

## 3. Put HTTPS in front

**[Caddy](https://caddyserver.com/docs/install)** gets the certificate by itself. This is the whole `/etc/caddy/Caddyfile`:

```caddy
piggy.example.com {
	encode
	reverse_proxy 127.0.0.1:4747
}
```

Nothing else is needed: Caddy has no limit for uploads, and passes the stream on that tells browsers about changes.

**nginx** needs a few settings. Without them, it refuses files over 1 MB, stores every upload on its own disk first, and
sends the web app without compression:

```nginx
server {
    listen 443 ssl;
    server_name piggy.example.com;
    ssl_certificate     /etc/letsencrypt/live/piggy.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/piggy.example.com/privkey.pem;

    # The limit of Piggy.
    client_max_body_size 1g;
    gzip on;
    gzip_types text/javascript text/css application/wasm;

    location / {
        proxy_pass http://127.0.0.1:4747;
        proxy_http_version 1.1;
        proxy_request_buffering off;
        # Piggy waits up to 90 seconds for the services and networks that it asks.
        proxy_read_timeout 100s;
    }
}
```

nginx buffers answers, which would hold back the streams that tell browsers about changes. Piggy turns that off for them
with the header `X-Accel-Buffering`, so leave `proxy_ignore_headers` alone.

Now open the address, enter the setup code, and choose a password.

## 4. Connect your accounts

Add them in the settings of Piggy, see [the README](../README.md#connect-your-accounts).

**Keep Piggy running** if you schedule posts for these accounts. Nobody but Piggy has them until they are due. After a
restart, or if the server was down, Piggy still publishes what is up to 15 minutes late. What is later than that does not
go out, and Piggy asks you for a new time. On Telegram, Piggy cannot look whether a post is there already. So it asks you
about each one that was due while it was down, and does not publish it by itself. Buffer and Postiz get a post as soon as
you schedule it, so they do not need Piggy at that time. A post that you publish by hand waits for you, however late it is.

**Postiz on the same server** is an option for more networks. It has
[a guide of its own](https://docs.postiz.com/self-host/installation/docker-compose), and is
much larger than Piggy: it runs PostgreSQL, Redis and Temporal, and
[needs](https://docs.postiz.com/self-host/installation/system-requirements) at least 2 vCPUs, 2 GB of RAM and 20 GB of
disk, better 4 vCPUs and 8 GB. In Piggy, enter its local address, `http://localhost:4007` with the ports of that guide,
so that the key never leaves the server. Docker opens published ports to the internet, past many firewalls. If a proxy
on the same server is in front of Postiz too, write `127.0.0.1:4007:5000` instead of `4007:5000` in its compose file.

## 5. Sign in to Claude or Codex

This is only for the AI buttons and alt texts. [Agents that write drafts](MCP.md) need nothing on the server.

Piggy runs one of these programs at a time, for some seconds. That needs up to 150 MB of memory for a text. For a photo
with 40 megapixels, it is 270 MB with Claude and 460 MB with Codex. So a server with 512 MB may be too small to describe
photos with Codex. You can turn that off in the settings of Piggy, under "AI".

Install one of them, or both, for all users:

- `claude`: from the [package repository of Anthropic](https://code.claude.com/docs/en/setup#install-with-linux-package-managers)
  for apt, dnf or apk, which puts it in `/usr/bin`.
- `codex`: download the file for your architecture from the [releases](https://github.com/openai/codex/releases/latest),
  such as `codex-x86_64-unknown-linux-musl.tar.gz`, and install it:
  `sudo install -m 755 codex-x86_64-unknown-linux-musl /usr/local/bin/codex`.

Piggy finds them there. For another place, set `PIGGY_CLAUDE_PATH` or `PIGGY_CODEX_PATH` with `systemctl edit piggy`, but not
to a home directory in `/home`, which the service cannot read.

Then sign in as the user of the service. Both print an address that you can open on any device:

```sh
cd /
sudo -u piggy -H claude auth login
sudo -u piggy -H codex login --device-auth
```

For Codex, first turn on "device code login" in the [security settings of ChatGPT](https://learn.chatgpt.com/docs/auth).
The sign-ins are stored in `/var/lib/piggy`, outside of the data of Piggy, so they are not in the backups below. The settings
of Piggy now show the models. Installed like this, neither program updates itself: update them with the system.

## 6. Install the app on your phone

Open the address in the browser and sign in.

- **iPhone and iPad**: in Safari, tap Share, then "Add to Home Screen", and leave "Open as Web App" on.
- **Android**: in Chrome, open the menu, then "Install and create shortcut", and "Install". Other versions call it "Add to
  Home screen".

The app keeps your drafts on the phone, so that you can write without a connection. On an iPhone, the installed app and
Safari do not share them, so sign in once more in the app.

**Notifications** tell you when a post needs you, for example because it was not published, because it is time to publish it
by hand, or because an account does not accept its login any more. Turn them on in the settings, under "This browser", on
each device that should get them. An iPhone or iPad only has them in the installed app.

They go through the push service of the company that makes the browser, such as Google, Mozilla, Apple or Microsoft. It
only passes them on: each one is encrypted, and only your browser can read it. The service sees the address of your Piggy,
and when something arrives. Your server has to be able to reach it over HTTPS. Signing out ends the notifications of that
browser, and a new password those of all others. For posts that go out through Buffer or Postiz, they can be late, because
Piggy asks there what became of a post only while it is open.

## Backups

Everything is in `/var/lib/piggy/data`: the database with your posts, and the images and videos in `media`. Stop Piggy
for the copy, so that both fit together:

```sh
sudo systemctl stop piggy
sudo sh -c 'umask 077; tar -C /var/lib/piggy -czf "/root/piggy-$(date +%F-%H%M).tar.gz" data'
sudo systemctl start piggy
```

This does no harm. Browsers go on offline for these seconds. If a post for one of your own accounts is due just then,
Piggy publishes it after the start, unless that is more than 15 minutes later, and on Telegram it asks you first. Buffer
and Postiz have theirs already. Do not copy the files while Piggy runs. The latest changes are in another file than the
database, and images can come and go in between.

**Keep backups as safe as a password.** They contain the logins of your accounts, and the keys of Buffer and Postiz.

### Restore

As soon as it starts, Piggy goes on with the posts that the backup has scheduled for your own accounts, also if you have
taken one back since. It only learns that from a browser, and what you scheduled later too. So have your browsers at hand
before you begin. If a post in the backup must not go out, do this well before its time.

```sh
sudo systemctl stop piggy
sudo mv /var/lib/piggy/data /var/lib/piggy/data.$(date +%F-%H%M)
sudo tar -C /var/lib/piggy -xzf /root/piggy-2026-01-31-0900.tar.gz
sudo chown -R piggy:piggy /var/lib/piggy/data
sudo -u piggy sqlite3 /var/lib/piggy/data/piggy.db "DELETE FROM token; DELETE FROM session;"
sudo systemctl start piggy
```

The line with `sqlite3` signs out all browsers and the [agents](MCP.md). Otherwise an agent could write before your
browsers are back, and what you signed out or revoked after the backup would work again. Now, in this order:

1. **Sign in on every browser that you use**, before you write or publish anything. The password is the one of the
   backup. If you have changed it since, change it again in the first browser, before you sign in on the others.
   Browsers have a copy of the texts, and of what became of each post. They bring back what the backup does not know,
   also what you deleted since. Begin with the one that you used last. It can say "Saved on the server" before it has
   noticed the restore, so go on once another browser or a private window shows what you wrote after the backup. A
   browser that wrote something offline can otherwise hide from the others that there was a restore.
2. **Look at your accounts, Buffer and Postiz before you publish something from after the backup again.** Piggy never
   publishes a post twice that it knows about. But if no browser remembers that a post went out, it looks like a draft
   again. [SYNC.md](SYNC.md#publishing) has the details.
3. **Create new tokens** for your agents. The logins of your accounts, and the keys of Buffer and Postiz are those of
   the backup too. Add the accounts again that you added since.
4. **Look for missing pictures and videos.** A browser only brings back the files that it has shown. The others are
   still in `media` in the old data, without a file extension. Copy them, add the right one, such as `.jpg`, and add
   them to the post again.
5. **Delete the old data** once you miss nothing, for example `sudo rm -r /var/lib/piggy/data.2026-02-01-1030`. It still
   has your keys and all files.

## Updates

Make a backup, then build the new version and replace the program and the service. What you entered with `systemctl edit`
stays:

```sh
git pull
wasm-pack build crates/rules --target web
(cd web && npm ci && npm run build)
cargo build --release
sudo install -m 755 target/release/piggy /usr/local/bin/piggy
sudo install -m 644 deploy/piggy.service /etc/systemd/system/piggy.service
sudo systemctl daemon-reload
sudo systemctl restart piggy
```

The restart does no more harm than the one for [a backup](#backups). Piggy updates its database at the start. An older
version refuses to open it then, so going back needs the backup.

Where Piggy is still open, it offers to reload into the new version. Do that in every browser and on every phone before you
go on: an older web app does not know what is new, such as the warning about drafts of agents.

## If something does not work

- `sudo journalctl -u piggy -e` shows the log. `Environment=RUST_LOG=debug` makes it longer.
- **"Piggy does not accept changes from this address"**: `PIGGY_PUBLIC_URL` is not what the address bar shows.
- **"another Piggy is using the data directory"**: only one at a time can use it. Before you start one by hand, stop the
  service with `sudo systemctl stop piggy`, or give the new one another `--data-dir`. Leave the file `piggy.lock` alone:
  it is free again as soon as that Piggy ends, also after a crash. `sqlite3` does not look at it, so always stop Piggy
  before you change the database.
- **Somebody else knows the password, or you lost a device**: choose a new password in the settings, under "Password".
  This signs out all other browsers. They still have their copy of your drafts, until you sign in there again and sign
  out. Agents keep their tokens. If one was on that device, revoke its token under "AI agents".
- **You forgot the password**: remove it, and Piggy prints a new setup code at the next start. This signs out all browsers,
  and keeps the posts, connections and tokens.

  ```sh
  sudo systemctl stop piggy
  sudo -u piggy sqlite3 /var/lib/piggy/data/piggy.db "DELETE FROM owner; DELETE FROM session;"
  sudo systemctl start piggy
  sudo journalctl -u piggy -e
  ```
