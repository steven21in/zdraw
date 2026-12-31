Draw's text fonts, cut down to Latin letters and common signs by `mkfonts.py` (its first
lines say how the `.lzo` files are laid out). All are under the SIL Open Font License 1.1,
see LICENSE.txt; none has a reserved name.

| Files | Typeface | From (npm) |
|---|---|---|
| sans, sans-bold | Inter 400, 700 | @fontsource/inter 5.3.2 |
| serif, serif-bold | EB Garamond 400, 700 | @fontsource/eb-garamond 5.3.1 |
| mono, mono-bold | JetBrains Mono 400, 700 | @fontsource/jetbrains-mono 5.3.1 |
| hand, hand-bold | Caveat 400, 700 | @fontsource/caveat 5.3.1 |
| poster | Bebas Neue 400 | @fontsource/bebas-neue 5.3.1 |

To make them again: `npm pack` each package, unpack them into one folder, then
`python mkfonts.py FOLDER`.
