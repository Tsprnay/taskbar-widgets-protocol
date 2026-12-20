# Test vectors

Each file is one case. `registry` is what the registry holds, with `alive` standing for the
result of the liveness check (SPEC.md section 4.3) and a missing key for a missing value;
`monitor`, `dpi` and `trayLeft` say which monitor to lay out and where its tray is.
`expect` is the layout: `live`, `leader`, `squeezed`, and `slots` with logical `offset` and
`width` and physical `left` and `right`, or `null` when the monitor has no `Space`.
