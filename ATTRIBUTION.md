# Attribution

Every file that is not code, with where it came from and its licence.

| Path | What | Source | Licence |
| --- | --- | --- | --- |
| `wit/plugin.wit` | the SolidCraft plugin interface | SolidCraft v0.54.1 by Tangency Labs (tangency-labs/solidcraft), `crates/craft-plugin/wit/plugin.wit`, unchanged | MIT OR Apache-2.0 (see NOTICE) |
| `drawing-importer/tests/mi201-r2000.dwg`, `mi201-r2000.dxf`, `mi201-r2018.dwg`, `mi201-r2018.dxf` | part drawing MI-201 (a bent clip plate), saved by AutoCAD as DWG and DXF 2000 and 2018 | WithShalom Studios (MosaicIron), the owner's own drawing, from [withshalom/blackcad](https://github.com/withshalom/blackcad) `corpus/mosaiciron-mi201`, as kept in DraftCraft (`crates/io/tests/data/mi201`) | MIT OR Apache-2.0 |

`drawing-importer/tests/plate-and-box.dxf` is original: the tests write it (`write_case_files`) from
a plate outline and a box solid made in code, the solid by this project's own ACIS writer
(`shared/acis`); `plate-and-box-binary.dxf` is the same drawing as binary DXF, written there by
DraftCraft's DXF writer. `plate-and-box-r2000.dwg`, `-r2004.dwg` and `-r2010.dwg` are that drawing
saved by DraftCraft's DWG writer (`draftcraft-io`, the commit the plugin pins) as AutoCAD 2000, 2004
and 2010 save it: `scripts/test-drawings` writes them. They are licensed MIT OR Apache-2.0. No
customer or third-party file is kept here.
