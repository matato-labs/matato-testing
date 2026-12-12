# Local DevPod replay

Use one dedicated, trusted Linux container with the local Docker provider. This is a persistent DevPod, **not a microVM**. A run removes its app and working directory, not the container or tools. Do not use this mode for untrusted code.

## Prepare once

On Linux x86_64 you need Docker and DevPod. On Omarchy, the template uses the host's `/usr/share/containers/seccomp.json` (containers-common) so the browser can create its isolated network namespace. A different host needs a compatible seccomp profile. Do not use privileged mode or disable Chromium's sandbox.

If DevPod is not on `PATH`, start a shell with `mise x 'github:loft-sh/devpod[asset_pattern=devpod-linux-amd64,bin=devpod]@0.6.15' -- bash`. This does not change your global mise configuration.

From this repository:

```sh
devpod provider add docker  # only if not configured
devpod up ./vm --id matato-testing --provider docker --ide none --configure-ssh=false --disable-daemon --open-ide=false
docker ps --filter label=dev.containers.id --format '{{.ID}}  {{.Names}}  {{.Image}}'
```

Select the ID of the workspace you just created. Copy `vm/` to customize it. It builds an Ubuntu image, applies the repository dotfiles with chezmoi, and installs the pinned runtimes and runner from `dotfiles/dot_config/mise/config.toml`. Use a guest runner with the same CLI options as the host. Node includes npm. The image includes the matching Playwright driver and Chromium. Install additional project dependencies **at image build time**, or stage a prepared build. Replay has loopback only, no host workspace mount, and no dependency downloads. Do not forward credentials or attach the Docker socket.

## Local script contract

From the app repository run `matato-testing execute --id <scenario> --local <container-id>`. Choose `--all` for direct HTTP bulk replay. Do not combine `--local` with another binding. For managed or verified suites use their existing explicit binding instead.

Review these planning outputs before replay:

- `.matato-testing/local.files` (optional): one literal project-relative input file or directory per line. Include only needed sources or built assets. No shell expansion, symlinks, credentials, or environment files. The runner includes saved suites, scenarios, and the script automatically. It does not copy the checkout or previous results.
- `.matato-testing/local.sh`: a Bash script **executed only inside the container**, with the staged project as its working directory. `start` builds or unpacks the staged app if necessary, starts it on `http://127.0.0.1:18765`, and returns success only when that app is ready. Use fresh synthetic state in the working directory. Redirect background process streams and record owned PIDs. `stop` must tolerate partial startup, stop only this run's processes and verify cleanup. Both operations have a two-minute limit.

MatatoTesting runs the normal direct replay after startup (ten-minute limit), returns the guest verdict, and imports the current redacted `latest.json` and bounded screenshot files into the repository's `.matato-testing/results/`. Pass `--no-screenshots` to skip browser capture in the guest. Import or deployment errors return exit 3; do not interpret an older report as the current result. The terminal prints the host paths after import.

Only one run can own the container at a time. If cleanup fails or the host dies, do not delete the guard or reuse the container blindly. Recreate that dedicated DevPod before retrying. Normal `--origin` replay does not inspect Docker or read the deployment script.
