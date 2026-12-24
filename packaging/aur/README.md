# Arch Linux packages

Both recipes install `/usr/bin/wsgator`, with the control deck and all CLI
commands. Use `wsgator` to build from source, or `wsgator-bin` to install the
Linux x86-64 binary from GitHub Releases.

After publishing a GitHub release, generate the two package directories:

```sh
python3 scripts/prepare_aur.py 0.21.0 /tmp/wsgator-aur
```

The generator pins the source to the release commit and the binary to the
release asset's SHA-256 digest. It writes `PKGBUILD` and `.SRCINFO` for each
package. Build each recipe with `makepkg` on Arch and submit those two files
to its own AUR Git repository.
