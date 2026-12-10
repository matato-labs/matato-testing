FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    bash build-essential ca-certificates curl git python3 unzip xz-utils zip \
    && rm -rf /var/lib/apt/lists/*
# x86_64 matches the published Linux MatatoTesting binary.
RUN curl -fsSL https://github.com/jdx/mise/releases/download/v2026.12.3/mise-v2026.12.3-linux-x64.tar.gz \
    | tar -xz -C /usr/local/bin --strip-components=2 mise/bin/mise
USER ubuntu
ENV HOME=/home/ubuntu PATH=/home/ubuntu/.local/share/mise/shims:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
COPY --chown=ubuntu:ubuntu dotfiles /opt/matato/dotfiles
WORKDIR /home/ubuntu
RUN mise x chezmoi@2.74.2 -- chezmoi apply --source /opt/matato/dotfiles \
    && mise install && mise reshim
ENV MATATO_BROWSER_DRIVER_DIR=/home/ubuntu/matato-driver \
    PLAYWRIGHT_BROWSERS_PATH=/home/ubuntu/browsers \
    MATATO_BROWSER_CHROMIUM=/home/ubuntu/browsers/chromium-1255/chrome-linux64/chrome
RUN mkdir "$MATATO_BROWSER_DRIVER_DIR" \
    && ln -s "$(mise which node)" "$MATATO_BROWSER_DRIVER_DIR/node" \
    && ln -s "$(mise where npm:playwright-core)/node_modules/playwright-core" "$MATATO_BROWSER_DRIVER_DIR/package" \
    && node "$MATATO_BROWSER_DRIVER_DIR/package/cli.js" install chromium --no-shell \
    && test -x "$MATATO_BROWSER_CHROMIUM"
USER root
RUN node "$MATATO_BROWSER_DRIVER_DIR/package/cli.js" install-deps chromium && rm -rf /var/lib/apt/lists/*
USER ubuntu
