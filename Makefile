.PHONY: build install install-greetd-dropin uninstall

# Installation paths
PREFIX ?= /usr/local
BINDIR ?= $(PREFIX)/bin
TMPFILESDIR ?= /etc/tmpfiles.d
TMPFILESCONF ?= ferrite.conf
DROPINDIR ?= /etc/systemd/system/greetd.service.d

# The terminal that `vt` names in /etc/greetd/config.toml
VT ?= 1

# The user that greetd runs Ferrite as: `user` in /etc/greetd/config.toml
GREETER_USER ?= greeter
GREETER_GROUP ?= $(GREETER_USER)

# Binary name
BINARY = ferrite
TARGET = target/release/$(BINARY)

build:
	cargo build --release

install:
	@test -f $(TARGET) || (echo "Error: Binary not found at $(TARGET)" && \
		echo "Please build the project first with: make build" && \
		echo "Then run: sudo make install" && exit 1)
	install -Dm755 $(TARGET) $(DESTDIR)$(BINDIR)/$(BINARY)
	install -d $(DESTDIR)$(TMPFILESDIR)
	sed 's/greeter greeter/$(GREETER_USER) $(GREETER_GROUP)/' systemd-tmpfiles.conf > $(DESTDIR)$(TMPFILESDIR)/$(TMPFILESCONF)
	chmod 644 $(DESTDIR)$(TMPFILESDIR)/$(TMPFILESCONF)
	@echo "Installation complete!"
	@echo "Don't forget to run: sudo systemd-tmpfiles --create $(TMPFILESDIR)/$(TMPFILESCONF)"

# Optional: keeps systemd's "[  OK  ] Started ..." lines off the login screen.
install-greetd-dropin:
	install -d $(DESTDIR)$(DROPINDIR)
	sed 's|^TTYPath=.*|TTYPath=/dev/tty$(VT)|' greetd-ferrite.conf > $(DESTDIR)$(DROPINDIR)/ferrite.conf
	chmod 644 $(DESTDIR)$(DROPINDIR)/ferrite.conf
	@echo "Installed for /dev/tty$(VT). Now run: sudo systemctl daemon-reload"
	@echo "It takes effect the next time the computer starts."

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/$(BINARY)
	rm -f $(DESTDIR)$(TMPFILESDIR)/$(TMPFILESCONF)
	rm -f $(DESTDIR)$(DROPINDIR)/ferrite.conf
	@echo "Uninstallation complete!"

