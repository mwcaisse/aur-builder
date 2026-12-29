# aur-builder

A wrapper around `aur-utils` to easily create AUR repositories and add/update packages in an automated fashion. All
package building takes place in a Docker container.

## Using a local pacman mirrorlist

The Docker image ranks mirrors when it is built. To use mirrors closer to your
build host, set `mirrorlist_path` in the `[image]` section of your config file.

```toml
[image]
mirrorlist_path = "/etc/pacman.d/mirrorlist"
```

`add`, `update` and `rebuild` mount this file read-only at
`/etc/pacman.d/mirrorlist` in the container. Relative paths are resolved from
the directory where you run `aur-builder`. Omit the setting to keep using the
image's built-in mirrorlist.

## Developing

### Testing

To run the unit tests:

```bash
cargo test --bin aur-builder
```

To run the integration tests:

```bash
cargo test --test '*'
```

To run all tests:

```bash
cargo test
```

The integration tests involve running the Docker container to build a few packages, therefore it takes a while, and is
recommended to run the unit and integration tests separately.