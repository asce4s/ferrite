# Ferrite

> **⚠️ Work in Progress (WIP)** - This project is currently under active development and may have incomplete features or bugs.

A terminal-based authentication interface for [greetd](https://git.sr.ht/~kennylevinsen/greetd), built with Rust and [ratatui](https://github.com/ratatui-org/ratatui).

<img width="1898" height="1005" alt="image" src="https://github.com/user-attachments/assets/d2e1f599-6c41-494d-bab8-2d541f248cc8" />


## Overview

Ferrite provides a clean, keyboard-driven TUI for authenticating users and starting desktop sessions through greetd. It automatically discovers available desktop sessions and system users, allowing for a streamlined login experience.

## Features

- 🖥️ Terminal-based user interface
- 🔐 Secure password input with masking
- 📋 Automatic session discovery (Wayland and X11)
- 👤 Automatic user discovery from `/etc/passwd`
- ⌨️ Keyboard navigation
- 🎨 Clean, minimal UI design

## Requirements

- Rust (latest stable version)
- greetd display manager
- Linux with systemd (for F1, F2 and the state directory)

## Building

```bash
# Clone the repository
git clone <repository-url>
cd ferrite

# Build the project
cargo build --release

# The binary will be at target/release/ferrite
```

## Installation

After building, you can install the binary:

**Using Make (recommended):**
```bash
# Build the project (as regular user, no sudo needed)
make build

# Install binary + systemd tmpfiles configuration (requires sudo)
# Add GREETER_USER=name if greetd runs the greeter as another user than "greeter"
sudo make install

# After installation, create the directories defined in the tmpfiles config
sudo systemd-tmpfiles --create /etc/tmpfiles.d/ferrite.conf
```

**Manual installation:**
```bash
# Install to /usr/local/bin (requires sudo)
sudo cp target/release/ferrite /usr/local/bin/

# Install systemd tmpfiles configuration (requires sudo)
sudo install -Dm644 systemd-tmpfiles.conf /etc/tmpfiles.d/ferrite.conf
sudo systemd-tmpfiles --create /etc/tmpfiles.d/ferrite.conf
```

If greetd runs the greeter as another user than `greeter`, change the name in
`systemd-tmpfiles.conf` first. Install to a directory that this user can read: your
own `~/.local/bin` usually is not one.

**Uninstall:**
```bash
sudo make uninstall
```

## Configuration

Ferrite automatically discovers:
- **Sessions**: From standard XDG directories:
  - `/usr/share/wayland-sessions`
  - `/usr/share/xsessions`
  - `/usr/local/share/wayland-sessions`
  - `/usr/local/share/xsessions`
  - `/etc/X11/Sessions`
  - `.local/share/wayland-sessions` and `.local/share/xsessions` in the home of the
    user that runs Ferrite, which is the greeter user and not you

  X11 sessions are started with `startx`, which needs `xinit` to be installed.

- **Users**: From `/etc/passwd`: root, and everyone in the ID range that
  `/etc/login.defs` sets, except accounts whose shell is `nologin` or `false`. For
  any other account, choose "Other user" and type the name.

## Usage

Configure greetd to use ferrite as the greeter. Example greetd configuration:

```toml
[terminal]
vt = 1

[default_session]
command = "ferrite"
user = "greeter"
```

### Keeping boot messages off the login screen

While the computer starts, systemd writes its `[  OK  ] Started ...` lines straight
to the console, on whichever terminal is showing. Ferrite repaints its screen, so
such lines disappear again, but it cannot stop them from being written. This can:

```bash
# VT is the number after `vt =` in /etc/greetd/config.toml
sudo make install-greetd-dropin VT=1
sudo systemctl daemon-reload
```

It starts greetd after the other start-up jobs and tells systemd that greetd uses
the console, as systemd does for its own text logins. On a slow start the login
screen can appear up to about 5 seconds later. To undo it, delete
`/etc/systemd/system/greetd.service.d/ferrite.conf`.

Messages from the kernel are separate. To allow only emergencies on the console:

```bash
echo 'kernel.printk = 1 4 1 7' | sudo tee /etc/sysctl.d/20-quiet-console.conf
```

## Controls

- **↑/↓**: Move between fields
- **←/→**: Change the session or the user
- **Enter**: Go to the next field, or log in from the password field
- **Esc**: Stop a login that is running, or clear the password and any message
- **F1** / **F2**: Shut down / reboot. Press the key twice.
- **Ctrl+Q**: Quit, only in a debug build (`cargo run`)

If the system asks for something else, such as a one-time code, the password field
shows the question and takes the answer.

## Project Structure

```
src/
├── main.rs      # Entry point & event loop
├── app.rs       # Application state & logic
├── ui.rs        # UI rendering
├── event.rs     # Event handling
├── auth.rs      # Authentication logic (greetd IPC)
├── power.rs     # Shutdown and reboot
├── state.rs     # Remembers the last user and session
├── util.rs      # Utility functions (session/user discovery)
└── widgets/     # Custom TUI widgets
    ├── mod.rs
    ├── widget.rs
    ├── text.rs
    └── select.rs
```

## Development

```bash
# Run in development mode
cargo run

# Run tests
cargo test

# Check for issues
cargo clippy

# Format code
cargo fmt
```

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

## Contributing

This project is currently in active development. Contributions are welcome, but please note that the codebase may be subject to significant changes.

## Acknowledgments

- Built with [ratatui](https://github.com/ratatui-org/ratatui)
- Uses [greetd-ipc](https://crates.io/crates/greetd_ipc) for authentication
- Inspired by [ly](https://github.com/fairyglade/ly), a TUI display manager for Linux

