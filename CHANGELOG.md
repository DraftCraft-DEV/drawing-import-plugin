# Changelog

## Unreleased

- A drawing's 3D solids follow its unit, as its 2D does: in a drawing in inches (or any unit but
  millimetres) they came in at the wrong size, read as millimetres, beside a sketch at the right one.

## 0.1.0

- Opens AutoCAD drawings, DWG (R13 to AutoCAD 2018 and later) and ASCII DXF, as a new design.
- The 2D drawing becomes a sketch on XY, in millimetres: lines, circles, arcs, ellipses, polylines
  (with their arcs), splines and block references (MINSERT arrays too), ends joined so outlines
  are closed profiles to extrude.
- 3D solids (3DSOLID and BODY) become exact solids in one Import feature, read through the ACIS
  translator the ACIS plugins share.
- The import report says what was scaled, approximated or left out.
