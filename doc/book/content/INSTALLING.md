# Installing

DrMem is a single executable, `drmemd`, and a configuration file. There aren't any pre-built executables so you build `drmemd` yourself. This isn't a hardship -- it takes one command -- and it's how you choose which features and drivers your installation includes. Nothing else needs to be installed to *run* `drmemd` (unless you choose the Redis backend, which needs a Redis server.)

This chapter helps you decide what to build, builds it, and gets it running.

## What You Need

- **Rust**, version 1.85 or newer (the Hue driver uses the 2024 edition of Rust, which was introduced in that release.) The easiest way to install it is [rustup](https://rustup.rs). If you already have Rust, `rustup update` brings it up to date.
- **Git**, to download the source.
- **A C compiler and linker** (`gcc` or `clang`). Some dependencies compile a little C code. On macOS, install the Xcode command line tools (`xcode-select --install`). On Debian/Ubuntu and Raspberry Pi OS, `sudo apt install build-essential`.
- A **Redis server**, but only if you build the Redis backend.

DrMem doesn't use OpenSSL; its TLS support is built-in so you don't need any development libraries installed.

## Obtaining the Source

```shell
$ git clone https://github.com/DrMemCS/drmem.git
$ cd drmem
```

DrMem is also published on [crates.io](https://crates.io/crates/drmemd), but releases there can be behind the source. At the time of this writing, the published `drmemd` is much older than the source and doesn't have all the features described in this book. Build from the source repository, so the software matches the documentation. After building, `drmemd --version` tells you which version you have.

## Choosing Features

Features are chosen when you build. They determine what the executable contains. You pass them to `cargo` as a comma-separated list after `--features`.

### Storage Backend (required)

You must select **exactly one** backend. If you select none, the build fails. (See [Storage Choices](BACKENDS.md) for more details.)

| Feature          | Description                                                                 |
|------------------|-----------------------------------------------------------------------------|
| `simple-backend` | Keeps only the latest value of each device, in memory. Nothing to install and it's the fastest. Values are lost when `drmemd` stops. |
| `redis-backend`  | Writes device values to a Redis server, which keeps a history of each device. Requires a Redis server and implies `graphql`. |

### Client Interface (optional)

| Feature    | Description                                                                         |
|------------|-------------------------------------------------------------------------------------|
| `graphql`  | Adds a built-in web server with a GraphQL interface. It's how dashboards, apps, and the [tutorials](TUTORIAL.md) read and set devices. It also provides discovery by mDNS. |
| `graphiql` | Adds a browser-based GraphQL client to the web server (at `/drmem`.) It's handy for experimenting and debugging. Implies `graphql`. |

If you don't include `graphql`, `drmemd` has no client interface: it runs its drivers and logic blocks and logs to the terminal, but you can't browse or set devices. That's a legitimate choice for a "set it and forget it" controller, but it makes debugging harder.

(There is also a `no-client` feature. It doesn't do anything; it is only a label used by the project's test setup. Just leave out `graphql`.)

### Drivers (optional)

The eight internal drivers (`counter`, `cycle`, `expression`, `integrate`, `latch`, `map`, `memory`, and `timer`) are always included. Drivers that talk to specific hardware or services are optional so you don't carry code you won't use:

| Feature                 | Driver       | Needs                                                  |
|-------------------------|--------------|--------------------------------------------------------|
| `drmem-drv-hue`         | `hue`        | A Philips Hue bridge (v2 API).                         |
| `drmem-drv-ntp`         | `ntp`        | A local `ntpd` to monitor.                             |
| `drmem-drv-sump`        | `sump-gpio`  | The author's custom sump pump monitor.                 |
| `drmem-drv-tplink`      | `tplink`     | TP-Link (Kasa) devices on the local network.           |
| `drmem-drv-weather-wu`  | `weather-wu` | A Weather Underground account and station.             |
| `all-drivers`           | all of them  |                                                        |

Select the drivers you need, or use `all-drivers` if you don't mind the extra code. If your configuration names a driver that wasn't built in, `drmemd` logs `no driver named ...` and exits, so a missing driver is easy to spot.

## Recipes

Pick the one that sounds like you:

| I want to...                                                                 | Build with                                                           |
|------------------------------------------------------------------------------|----------------------------------------------------------------------|
| Try DrMem out and follow the tutorials.                                      | `--features simple-backend,graphiql`                         |
| Control things with logic blocks and look at them with a dashboard or app.   | `--features simple-backend,graphql` plus the drivers you need        |
| Keep a history of my devices (graphs, debugging, "what happened last night?") | `--features redis-backend` plus the drivers you need                 |
| Run a small, headless controller on a Raspberry Pi with no client interface. | `--features simple-backend` plus the drivers you need                |
| Include everything.                                                          | `--features redis-backend,graphiql,all-drivers`                      |

For example, an installation with Philips Hue lights, a TP-Link dimmer, and a history in Redis would use `--features redis-backend,drmem-drv-hue,drmem-drv-tplink`.

## Building

To build and leave the executable in the source tree:

```shell
$ cargo build --release --features simple-backend,graphql
```

The executable is `target/release/drmemd`. Copy it wherever you like. A release build can take several minutes (longer on a small computer such as a Raspberry Pi) but the result is small and efficient. For quick experiments, leave off `--release`; the build is faster and the executable is `target/debug/drmemd`.

To build and copy the executable into Cargo's `bin` directory (usually `~/.cargo/bin`, which `rustup` adds to your `PATH`), run this from the root of the source tree:

```shell
$ cargo install --path drmemd --features simple-backend,graphql
```

If you're building for a small board, you can also cross-compile on a faster computer using the usual Rust techniques (add the target with `rustup target add`, and provide a linker for it.) Since DrMem doesn't depend on OpenSSL, this is simpler than it is for many projects.

When you update the source (`git pull`), rebuild with the same features.

## Checking Your Build

```shell
$ drmemd --version
DrMem Mini Control System 0.7.2
$ drmemd --help
```

(If you didn't use `cargo install`, run the executable using its path, e.g. `./target/release/drmemd --version`.)

To check that it really works, create a minimal `drmem.toml` in an empty directory:

```toml
latitude = 41.88
longitude = -87.63
```

(`latitude` and `longitude` are required in any configuration file. Use your own location.) Start `drmemd -v` from that directory. You'll see it start up and, if you included `graphql`, start the web server. With `graphql`, this confirms it's responding:

```shell
$ curl -s -X POST http://localhost:3000/drmem/q \
    -H 'content-type: application/json' \
    -d '{"query": "{ driverInfo { name } }"}'
```

The reply lists the drivers that are built into your executable. This is a handy way to confirm that the drivers you selected are really there. Continue with [Tutorial 1](TUTORIAL.md) to create devices.

## Configuring

`drmemd` reads one TOML file, `drmem.toml`, once at startup. It uses the first of these that exists:

1. `./drmem.toml` (the current directory)
2. `$HOME/.drmem.toml`
3. `/usr/local/etc/drmem.toml`
4. `/usr/pkg/etc/drmem.toml`
5. `/etc/drmem.toml`

For a permanent installation, put the file in `/etc` (or `/usr/local/etc`.) Be aware that the current directory is checked *first*, so if `drmemd` is started from a directory that has a stray `drmem.toml`, that file wins. If the file has an error, `drmemd` reports it and exits; it won't try the next location. Use `drmemd --print-config` to see what it loaded without starting anything. The [Configuration](CONFIGURATION.md) chapter describes every field.

### Setting up Redis

If you built the Redis backend:

1. Install a Redis server (version 5.0 or newer, since DrMem stores history in Redis "streams") with your system's package manager and make sure it's running.
2. If your Redis server isn't running on the same computer, with the default port, add a `[backend]` section to `drmem.toml`:

```toml
[backend]
addr = "192.168.1.20:6379"
dbn = 3
```

The `addr` must be an IP address and port (a host name won't work), and DrMem doesn't support Redis passwords or TLS, so use a Redis server on the same machine or on a network you trust. `dbn` selects the Redis database number. By default, a release build uses database 0 and a debug build uses database 1, so experiments with a debug build won't disturb the history you're keeping with your release build.

The `max_history` field of each `[[driver]]` is a hint to the backend of how many readings of each device to keep. See [Storage Choices](BACKENDS.md).

## Network and Security

If you included `graphql`, the server listens on port 3000 on **all network interfaces** by default and, unless you configure security, **anyone who can reach that port can read and set every device**. Decide how exposed you want to be:

- If only programs on the same computer need access, restrict the server to the loopback address:

  ```toml
  [graphql]
  addr = "127.0.0.1:3000"
  ```

- If other computers need access, keep DrMem on a network you trust and use your firewall to limit who can connect to TCP port 3000.
- For stronger protection, configure the `[graphql.security]` table, which makes the server use TLS and only accept clients whose fingerprints you list. See the [Configuration](CONFIGURATION.md) chapter.

`graphql` also announces itself with mDNS (service `_drmem._tcp`) so applications on the local network can find it. If discovery doesn't work, check that your firewall allows mDNS (UDP port 5353).

## Running at Boot

`drmemd` runs in the foreground and logs to the terminal (standard output), so let your system's service manager run it. This is an example `systemd` unit for a Linux system, with `drmemd` copied to `/usr/local/bin` and the configuration in `/etc/drmem.toml`. Save it as `/etc/systemd/system/drmemd.service`:

```ini
[Unit]
Description=DrMem control system
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=/usr/local/bin/drmemd
Restart=always
RestartSec=5
DynamicUser=yes

[Install]
WantedBy=multi-user.target
```

Then enable and start it, and watch the log:

```shell
$ sudo systemctl enable --now drmemd
$ journalctl -u drmemd -f
```

A few details to keep in mind:

- Use `Restart=always`, not `Restart=on-failure`. When `drmemd` stops because of a configuration or driver error, it logs the problem but still exits with a success status, so `on-failure` wouldn't restart it.
- The service has no `WorkingDirectory`, so `./drmem.toml` isn't found and `/etc/drmem.toml` is used. That's what you want.
- Raise the log level to `info` for the first few runs by adding `log_level = "info"` to `drmem.toml` (the default is to only log warnings and errors.)
- Changes to `drmem.toml` take effect after `sudo systemctl restart drmemd`.
- If a driver needs access to hardware (a serial port or GPIO, for instance) the unprivileged `DynamicUser` may not be allowed to use it. Create a dedicated user in the right group and use `User=` instead.

On macOS, use a `launchd` job and on other systems use whatever service manager they have; the requirements are the same: run `drmemd` with no arguments, restart it when it exits, and make sure the network is up first.

## Troubleshooting

| Symptom                                                                 | Likely Cause and Fix                                                      |
|-------------------------------------------------------------------------|---------------------------------------------------------------------------|
| The build fails with an error about the `edition2024` feature or an unknown manifest key | Your Rust is too old. Run `rustup update`.                              |
| The build fails with `unresolved import crate::backends::store` or `cannot find type Instance in module backends` | You didn't select a backend. Add `simple-backend` or `redis-backend`. |
| The build fails because a C compiler or linker can't be found            | Install the compiler tools described in "What You Need".                  |
| `drmemd` prints ``missing field `latitude` `` and exits                  | Add `latitude` and `longitude` to `drmem.toml`.                          |
| `ERROR no driver named X`                                                | The driver isn't built into your executable. Rebuild with its feature.    |
| `drmemd` does nothing and doesn't log                                    | It only logs warnings and errors by default. Use `-v` or set `log_level`. |
| The tutorials' queries fail with errors such as `Unknown field "control"` | You're running an older `drmemd` (such as the one on crates.io). Build from the source repository. |
| Clients on other computers can't connect                                 | Check `[graphql] addr` (is it `127.0.0.1`?) and your firewall for TCP port 3000. |
| `http://MACHINE:3000/drmem` isn't found                                   | The executable wasn't built with the `graphiql` feature. `/drmem/q` still works for other clients. |
| Redis errors at startup                                                  | Check that Redis is running, that `addr` is an IP address and port, and that it's Redis 5.0 or newer. |
