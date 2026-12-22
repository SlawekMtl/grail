# Shared helpers for the Capy Setup scripts. Sourced, never run.

GRAIL_CAPY_STATE="$HOME/.cache/grail-capy"
# The Node version the repository targets.
NODE_VERSION=22.23.4
export NVM_DIR="${NVM_DIR:-/usr/local/share/nvm}"
export PATH="$HOME/.local/bin:$PATH"

# Every file that changes what an install produces: lockfile, manifests, patches, toolchain
# pins, the repository's Linux bootstrap and the tool installer itself.
install_inputs_hash() {
  {
    cat pnpm-lock.yaml pnpm-workspace.yaml package.json rust-toolchain.toml \
      apps/desktop/rust-toolchain.toml scripts/setup-linux-others.sh \
      scripts/setup-devtools.sh .capy/tools.sh .capy/lib.sh
    find patches -type f -print0 | sort -z | xargs -0 cat
  } | sha256sum | cut -d' ' -f1
}
