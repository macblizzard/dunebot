# The `dune-genui` plugin bundle

`dune-genui/desktop/plugin.js` is the generated card plugin the Dunebot apps load from
`/v1/genui/plugin.js`. Dune upstream does not ship it, so it is versioned here and installed into
`<engine>/plugins/dune-genui` by `setup/install.sh` (from this directory on `--from-source`, and
from the release's `dune-genui-plugin.tar.gz` otherwise).

It is a build output, not hand-edited source. Refresh it from the engine checkout that builds the
plugin — `<engine-checkout>/plugins/dune-genui/` in the engine's source tree, keeping
`desktop/plugin.js` and `.digest` together:

```sh
cp -R <engine-checkout>/plugins/dune-genui/. setup/plugins/dune-genui/
```

The release workflow tars this directory as-is; `Tests/test_installer_duned.py` refuses a tree
without a non-trivial `desktop/plugin.js`.
