# Changelog

## Unreleased

- An elliptical arc comes in exactly, as a rational quadratic spline on the ellipse, instead of a
  spline through points on it; the import report's `drawing.elliptical_arcs` note is gone with the
  approximation.

## 0.1.0

- Opens AutoCAD drawings, DWG (R13 to AutoCAD 2018 and later) and ASCII DXF, as a new design.
- The 2D drawing becomes a sketch on XY, in millimetres: lines, circles, arcs, ellipses, polylines
  (with their arcs), splines and block references (MINSERT arrays too), ends joined so outlines
  are closed profiles to extrude.
- 3D solids (3DSOLID and BODY) become exact solids in one Import feature, read through the ACIS
  translator the ACIS plugins share.
- The import report says what was scaled, approximated or left out.
