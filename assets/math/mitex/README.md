# MiTeX specifications

These files come from the `specs` folder of the MiTeX 0.2.4 Typst package
(<https://github.com/mitex-rs/mitex>), distributed under the Apache License 2.0 in
[LICENSE](LICENSE). They define the Typst functions used by formulas that the `mitex` crate
converts from LaTeX.

`latex/standard.typ` is modified: it no longer imports the `xarrow` package and defines
`xarrow` with Typst's `math.stretch` instead.
