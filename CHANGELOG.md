# Changelog

## Unreleased

- A drawing too large for SolidCraft to open from a plugin (about 130,000 curves or more) is
  refused with its size and what to do, instead of SolidCraft's "wrote a design SolidCraft can't
  read".
- An AutoCAD R11 or R12 DWG opens, read by DraftCraft's R11/R12 reader; it was refused.
- A DWG saved for AutoCAD 2010 or older brings its 3D solids (SAT text, or from 2004 binary ACIS,
  in the entity), read as DraftCraft's DWG reader reads them. Such a DWG with solids was refused.
- A solid that can't be read no longer stops the drawing opening: its 2D comes in, and the report
  says what was left out. A solid inside a block is counted as left out instead of dropped silently.
- A drawing's 3D solids follow its unit, as its 2D does: in a drawing in inches (or any unit but
  millimetres) they came in at the wrong size, read as millimetres, beside a sketch at the right one.
- Binary DXF opens, of every version, as its ASCII DXF does (solids included), whatever the file
  is named. It was refused.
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
