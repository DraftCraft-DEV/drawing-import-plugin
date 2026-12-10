# Drawing Importer

Opens AutoCAD drawings (`.dwg`, `.dxf`) in SolidCraft: the 2D drawing as a sketch to extrude, and
the drawing's 3D solids as exact solids. DWG and DXF are the drawing formats AutoCAD and most 2D and
3D CAD programs save and exchange; plate layouts, profiles, flange patterns and part outlines
usually arrive as one.

This is a plugin for [SolidCraft](https://github.com/tangency-labs/solidcraft) by Tangency Labs, the open-source
parametric CAD app. It is made by [DraftCraft Engineering Ventures {D.E.V.}](https://github.com/DraftCraft-DEV) and is not
part of SolidCraft or made by Tangency Labs. Its partner, the
[Drawing Exporter](https://github.com/DraftCraft-DEV/drawing-export-plugin), does the other direction.

It uses only SolidCraft's public plugin interface (`formats@0.2`), runs in SolidCraft's sandbox with no
network and no file access of its own, and needs SolidCraft 0.54.0 or later.

## Install

1. Download `drawing-importer.zip` from the [latest release](https://github.com/DraftCraft-DEV/drawing-import-plugin/releases/latest).
2. In SolidCraft, open **Preferences › Plugins**, choose **Install plugin…** and pick the `.zip`.
3. The confirmation screen shows what the plugin asks for; **Install** approves it.

SolidCraft then offers new releases of this repository on the plugin's card.

SolidCraft reads a DXF's 2D geometry itself; to open a `.dxf` with this importer (for its 3D solids
too), choose **AutoCAD drawings** in the Open dialog, or the importer's entry in the Plugins menu.
A `.dwg` always opens with it.

## What the importer makes

File › Open of a drawing opens a **new design** named after the file, with:

- **a sketch on the XY plane** (`<name> drawing`) holding the drawing's 2D geometry:
  - lines, circles, arcs, ellipses, lightweight and old-style polylines (their bulges as arcs) and
    splines (B-splines with their own knots and weights, or through their fit points); an
    elliptical arc (a sketch's ellipse is whole) as the rational quadratic spline it is, exactly;
  - block references expanded where they are placed, turned and scaled, MINSERT arrays included,
    blocks within blocks to 16 deep;
  - mirrored geometry (drawn with an extrusion direction of −Z) where it shows on the drawing;
  - scaled to millimetres from the drawing's units (`$INSUNITS`; a drawing that names none is
    taken as millimetres);
  - ends that meet within 0.0001 mm joined into one point, so a drawn outline is a closed profile
    that Extrude, Revolve and the other sketch features take straight away;
- **an Import feature** named after the file holding the drawing's 3D solids (3DSOLID and BODY) as
  exact solids: planes, cylinders, cones, spheres, tori and spline surfaces. They are kept as STEP
  text, the way SolidCraft keeps every imported B-rep, so the design reopens without the drawing,
  and later features (holes, fillets, cuts, joins) build on them like on any imported part.
  A solid is in the drawing's units, as its 2D is, and is scaled to millimetres the same way.

A drawing with only 2D geometry gets only the sketch; one with only solids, only the Import feature.

The import report says what happened (`drawing.*` codes):

| Code | When |
|---|---|
| `drawing.units` | the sketch and solids were scaled to millimetres from the drawing's unit |
| `drawing.left_out` | entities that are not drawing geometry were left out, by type: text, dimensions, hatches, regions, meshes, images |
| `drawing.solids_missing` | solids with no shape the importer reads |
| `drawing.solids` | the solids could not be read; the 2D still comes in |

### Formats

- **DWG**, R11 to AutoCAD 2018 and later (`AC1009` to `AC1032`), read by DraftCraft's DWG codec; R11
  and R12, a format of their own, by DraftCraft's R11/R12 reader (they name no unit: millimetres).
  Solids are read from every version: AutoCAD 2013 and later keep them in the file's data store,
  older versions in the entity (SAT text, or from 2004 binary ACIS). A solid that can't be read is
  reported, and the drawing's 2D still comes in.
- **DXF**, ASCII and binary, every version: solids from their own groups (AutoCAD 2010 and older,
  SAT text) or the `ACDSDATA` section (AutoCAD 2013 and later, binary ACIS). Line endings LF, CR LF
  or CR. Binary DXF is read by DraftCraft's DXF reader, whatever the file is named (some programs
  save binary DXF as `.dwg`).

Paper space is left out: the model is what is drawn in model space. A solid inside a block is not
placed by its references yet; the report counts it (`3DSOLID in a block`). Files are limited to 64 MiB. A drawing whose design SolidCraft could not read back (about
130,000 curves or more: SolidCraft reads a plugin's design within a 256 MiB memory estimate) is
refused with its curve count, before anything is written.

## Build and test

Needs Rust with the `wasm32-unknown-unknown` target, [`wasm-tools`](https://github.com/bytecodealliance/wasm-tools)
and the `solidcraft-cli` of a SolidCraft release (v0.54.1 or later).

```sh
cargo test                                              # the readers and the design, natively
scripts/build.sh                                        # the component and target/drawing-importer.zip
solidcraft-cli plugin check drawing-importer
solidcraft-cli plugin test drawing-importer --require-cases   # the test cases on the real SolidCraft host
```

- `src/dxf.rs` reads a DXF's geometry and expands its blocks; `src/dwg.rs` reads a DWG through
  [DraftCraft's DWG codec](https://github.com/DraftCraft-DEV/DraftCraft/tree/main/crates/dwg)
  (`draftcraft-dwg`, pinned by commit in `Cargo.toml`) straight into the same geometry, and finds its
  solids in the data store; `src/sketch.rs` makes the sketch.
- `shared/acis/` is the ACIS translator the ACIS Importer and Exporter carry, kept in step, ported
  from DraftCraft's and the same code SteelCraft uses. It reads ACIS records with
  [cadmpeg-asm](https://crates.io/crates/cadmpeg-asm) and builds and checks the solids with
  [solidcore](https://github.com/tangency-labs/solidcore), SolidCraft's own kernel.

The test drawings are the owner's MI-201 part drawing as AutoCAD saved it, and a plate drawing the
tests write themselves (see `ATTRIBUTION.md`). No customer or third-party drawing is kept here.

## Releasing

Set `version` in `drawing-importer/plugin.json` and `Cargo.toml`, add its section to `CHANGELOG.md`, then push a tag
`v<version>`. The release workflow checks, tests and publishes `drawing-importer.zip`.

## Credits

Made by DraftCraft Engineering Ventures ({D.E.V.}) for SteelCraft (by D.E.V.) and the SolidCraft community.

SolidCraft is Tangency Labs' project and name; AutoCAD, DWG and DXF are Autodesk's products and names, and
ACIS is Spatial Corp.'s format and name. This plugin uses them only to say what it is for, and is not made
by or affiliated with any of them.

## Licence

Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.

Licensed under either of

- the Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>), or
- the MIT License ([`LICENSE-MIT`](LICENSE-MIT) or <https://opensource.org/licenses/MIT>),

at your option, the same terms as SolidCraft and every DraftCraft Engineering Ventures project.

The plugin's package links cadmpeg-asm and solidcore, both under the Apache License 2.0; the package as
a whole may be used under the Apache License 2.0.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this
work, as defined in the Apache-2.0 licence, shall be dual licensed as above, without any additional
terms or conditions.

`NOTICE` and `ATTRIBUTION.md` list the third-party material and its licences.
