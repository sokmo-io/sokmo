# Rust, Go and PHP versions

Rust and Go apps are compiled in GitHub Actions, so their repository decides the version. There is no setting for it in the panel, and two sites on one server can use different versions. **Create a site** shows the version it found in the repository, and the file that says it.

Sokmo shows the version of each release:

- **On the deploy page,** after the times: "built with Go 1.27.1".
- **On the site page,** next to the language's logo: the version of the live release.
- **When you roll back,** in the question before it starts: the version you go back to.
- **Over [MCP](mcp.md),** as `built_with` in `site_status` and `deploy_log`.

## Rust

Add `rust-toolchain.toml` next to `Cargo.toml`:

```toml
[toolchain]
channel = "1.100.1"
```

The build then uses exactly this version. To raise it, change `channel`, commit and push.

Without the file, each build uses the newest stable Rust.

## Go

`go.mod` names the version. The `toolchain` line wins; without one, the `go` line counts:

```
go 1.27.0

toolchain go1.27.1
```

Write all three numbers. With only `go 1.27`, the build takes a 1.27 release that GitHub has ready, which may not be the newest.

To raise the version for your builds, run this, then commit `go.mod` and push:

```bash
go get toolchain@go1.27.4
```

`go get go@1.27.4` raises the `go` line instead: the oldest Go that may compile the app.

## PHP

A PHP site has one version, which you choose when you create it. The build needs the same one, because Composer chooses packages for the PHP it runs on.

**[Built on its own server](builds.md):** the build always uses the PHP version of the site. There is nothing to keep in step.

**Built in GitHub Actions:** in Sokmo's workflow it is one line:

```yaml
PHP_VERSION: '8.5'
```

To move a live site:

1. In the panel, open the **PHP** page of the site and choose **Change version**. Sokmo tries the new version beside the running site and moves only when the health page answers.
2. Put the new version in `PHP_VERSION`, commit and push. Until then the settings show which version the build uses.

When you go to an older version, do step 2 first: packages chosen for a newer PHP may refuse to start on an older one, and the site then stays where it is.

In a workflow of your own with `shivammathur/setup-php`, the version is a line of that step:

```yaml
- uses: shivammathur/setup-php@v2
  with:
      php-version: '8.5'
  env:
      update: true
```

Name two numbers, such as `8.5`: the action ignores a third one. `update: true` takes the newest 8.5 release instead of the one GitHub has ready. To raise the version, change `php-version`, commit and push.

## After a security release

1. Raise the version as above. A Rust app without `rust-toolchain.toml` only needs a new build: open the workflow under **Actions** on GitHub and choose **Run workflow**.
2. Let Sokmo deploy the build.
3. Check the version on the site page. Releases built before keep the old version, also when you roll back to one.

## If no version is shown

The release comes from a workflow that does not send it yet. It deploys as before. To add it, open `.github/workflows/sokmo.yml` in your repository and put one line in the **Package** step, just above the line that starts with `tar -C "$release"`.

Rust:

```bash
rustc --version | sed -nE 's/^rustc ([^ ]+).*/Rust \1/p' > "$release/.sokmo-built-with"
```

Go:

```bash
go version "$BINARY_NAME" | sed -nE 's/.*: go([^ ]+).*/Go \1/p' > "$release/.sokmo-built-with"
```

In your own workflow, write the same file at the top of `release.tar.gz`: one line with `Rust`, `Go` or `PHP`, a space and the version, at most 32 characters. Sokmo ignores any other text.
