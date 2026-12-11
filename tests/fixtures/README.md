<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Test fixtures

No game data lives here. Everything is synthetic or openly licensed.

## `dem/*.tif`: Copernicus GLO-30 crops

Small crops of the Copernicus DEM GLO-30 (30 m) near Berchtesgaden, about 15 KB each.

> © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the
> European Union and ESA; all rights reserved

| File | Content |
|---|---|
| `koenigssee.tif` | 109 × 73 px around the Königssee (surface at 47.5534 °N, 12.9765 °E is 602 m) |
| `seam_w.tif` | 72 × 73 px, the last columns of tile `N47_00_E012_00` |
| `seam_e.tif` | 73 × 73 px, the first columns of tile `N47_00_E013_00` |

The two seam files meet exactly where the two source tiles meet (Copernicus tiles are centred on whole
degrees, so the seam lies half a pixel west of 13 °E). They test that heights stay continuous across tiles.

Created with GDAL (needs network access; the tests do not):

```sh
B=https://copernicus-dem-30m.s3.amazonaws.com
T12=Copernicus_DSM_COG_10_N47_00_E012_00_DEM; T13=Copernicus_DSM_COG_10_N47_00_E013_00_DEM
CO="-co TILED=YES -co BLOCKXSIZE=64 -co BLOCKYSIZE=64 -co COMPRESS=DEFLATE -co PREDICTOR=3"
gdal_translate -q $CO -projwin 12.96 47.56 12.99 47.54 /vsicurl/$B/$T12/$T12.tif koenigssee.tif
gdal_translate -q $CO -projwin 12.98 47.64 13.00 47.62 /vsicurl/$B/$T12/$T12.tif seam_w_full.tif
gdal_translate -q $CO -srcwin 0 0 72 73 seam_w_full.tif seam_w.tif   # drop the padding column outside the tile
gdal_translate -q $CO -projwin 13.00 47.64 13.02 47.62 /vsicurl/$B/$T13/$T13.tif seam_e.tif
```

Reference values: `gdallocationinfo -wgs84 -valonly koenigssee.tif 12.9765 47.5534` prints 602.

## `landcover/koenigssee.tif`: ESA WorldCover crop

A 360 × 240 px crop (10 m pixels, about 6 KB) of ESA WorldCover 2021 v200 around the Königssee, tile `N45E012`.

> © ESA WorldCover project 2021 / Contains modified Copernicus Sentinel data (2021) processed by ESA WorldCover
> consortium, licensed CC BY 4.0

Class values (`gdallocationinfo -valonly -geoloc koenigssee.tif <lon> <lat>`): 80 (water) at 12.9765 °E 47.5534 °N,
30 (grassland) at 12.9605 °E 47.5595 °N, 10 (tree cover) at 12.9605 °E 47.541 °N.

Created with GDAL (needs network access; the tests do not):

```sh
U=/vsicurl/https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/ESA_WorldCover_10m_2021_v200_N45E012_Map.tif
gdal_translate -q -co TILED=YES -co BLOCKXSIZE=64 -co BLOCKYSIZE=64 -co COMPRESS=DEFLATE \
  -projwin 12.96 47.56 12.99 47.54 $U koenigssee.tif
```

## `osm/koenigssee.osm.pbf`: OpenStreetMap crop

A 38 KB extract of OpenStreetMap around the Königssee: water, rock, built-up and forest areas, with the complete
ways and multipolygon relations that touch 12.96–12.99 °E, 47.54–47.56 °N. The forest and wood areas are read as
ground areas (the tags they keep are listed in `surface::GROUND_TAGS`).

> © OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright

Created with `osmium` 1.19 from the Geofabrik extract `oberbayern-latest.osm.pbf` of 2026-11-06:

```sh
osmium tags-filter oberbayern-latest.osm.pbf -o filtered.osm.pbf \
  wr/natural=water,glacier,bare_rock,scree,shingle,wood \
  wr/landuse=reservoir,residential,industrial,commercial,farmyard,military,forest
osmium extract -b 12.96,47.54,12.99,47.56 -s smart filtered.osm.pbf -o koenigssee.osm.pbf
```

`koenigssee_west.tif` is the western half of it (180 × 240 px, `-srcwin 0 0 180 240`), for tests of partial coverage.

`osm/koenigssee_cut.osm.pbf` is that file cut again (`osmium extract -b 12.97,47.545,12.98,47.552 -s simple`): the lake is cut at the border and its rings do not close, as in a real regional extract.

`osm/koenigssee_north.osm.pbf` and `osm/koenigssee_south.osm.pbf` split the lake: each has only the ways that touch
its half (`osmium extract -b 12.9,47.548,13.1,47.7 -s simple` and `-b 12.9,47.4,13.1,47.552 -s simple`), so each alone
cannot close the lake's ring, and the two together can.

## `osm/koenigssee_roads.osm.pbf`: roads and paths at the Königssee

A 9 KB extract of the highway ways that lie in 12.96-12.99 °E, 47.54-47.56 °N, the area of the DEM crop: seven
`tracktype=grade2` tracks (gravel roads for the build), footpaths, hiking paths (`sac_scale`) and two small bridges. It lets
the build tests of the roads run on the same ground as the others.

> © OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright

```sh
osmium extract -b 12.96,47.54,12.99,47.56 --strategy=complete_ways oberbayern-latest.osm.pbf -o all.osm.pbf
osmium tags-filter all.osm.pbf w/highway -o koenigssee_roads.osm.pbf
```

## `osm/schoenau.osm.pbf` and `osm/schoenau_cut.osm.pbf`: a village with roads

`schoenau.osm.pbf` (138 KB) is every element that touches 12.978–12.992 °E, 47.596–47.606 °N in Schönau am Königssee:
a secondary road, tertiary, residential and service streets, tracks (`tracktype` grade 1, 2 and 4), footpaths,
steps, hiking paths (`sac_scale`), a via ferrata, 8 bridges and a tunnel. It tests the road classification and the
reading of `highway` ways. `schoenau_cut.osm.pbf` (8 KB) is that file cut again with `-s simple`: its 22 highway ways and its 2 streams and rivers
keep all their node references but only the nodes inside the box, so most of them miss nodes, as in a regional
extract that cuts a road. It is also the valid seed of the `osm_ways` fuzz target.

> © OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright

Created with `osmium` from the Geofabrik extract `oberbayern-latest.osm.pbf` of 2026-11-06:

```sh
osmium extract -b 12.9780,47.5960,12.9920,47.6060 --strategy=complete_ways oberbayern-latest.osm.pbf -o schoenau.osm.pbf
osmium extract -b 12.9830,47.5970,12.9870,47.6000 --strategy=simple schoenau.osm.pbf -o schoenau_cut.osm.pbf
```

## `imagery/sentinel2_crop.tif`: Sentinel-2 crop

A 67 × 67 px crop (10 m pixels, EPSG:32633, 8 bit RGB, DEFLATE) of the true colour image of the Sentinel-2 L2A scene
`S2C_T33TUN_20250919T101514_L2A` around the Königssee (12.970–12.979 °E, 47.554–47.560 °N). It is also the seed of
the `imagery_tile` fuzz target.

> Contains modified Copernicus Sentinel data 2025

Created with GDAL (needs network access; the tests do not):

```sh
U=/vsicurl/https://e84-earth-search-sentinel-data.s3.us-west-2.amazonaws.com/sentinel-2-c1-l2a/33/T/UN/2025/9/S2C_T33TUN_20250919T101514_L2A/TCI.tif
gdal_translate -q -projwin_srs EPSG:4326 -projwin 12.970 47.5600 12.9785 47.5542 \
  -co COMPRESS=DEFLATE -co PREDICTOR=2 $U sentinel2_crop.tif
```

Reference values: the pixel centres (347275, 5269395), (347605, 5269065) and (347935, 5268735) in EPSG:32633 are
(100, 105, 75), (2, 8, 5) and (1, 9, 5) in `gdallocationinfo -wgs84 -valonly`.

## `osm/waterways.osm.pbf`: streams, rivers and roads, synthetic

Made up for the tests, not taken from OpenStreetMap, so it has no attribution. Ten ways of three nodes each,
from 12.980 to 12.990 °E at 47.5995 to 47.604 °N: a `highway=track`, `waterway=stream`, `ditch` and `drain`, a stream
with `tunnel=culvert`, a way with `highway=track` and `waterway=stream`, a stream with `intermittent=yes`, a river, a
canal and a stream with `tunnel=no`. It tests which ways `ways_from` keeps and which `water_lines` returns. It is
also a valid seed (`valid_waterways`) of the `osm_ways` fuzz target. Made with `osmium cat` from an `.osm` file.

## `osm/lots.osm.pbf`, `water_only`, `lot_broken` and `water_broken`: lots, synthetic

Made up for the tests, not taken from OpenStreetMap, so they have no attribution. Each has its source beside it as
an OPL text file (`osm/<name>.opl`); the PBF is made from it with

```sh
osmium cat -F opl lots.opl -o lots.osm.pbf --overwrite
```

(osmium 1.19; the same for `water_only`, `lot_broken` and `water_broken`).

- `lots.osm.pbf`: ways tagged `amenity=parking` (with `parking=surface`, `surface=asphalt`), `tourism=camp_site`,
  `tourism=caravan_site`, `highway=rest_area`, `amenity=tourist_bus_parking`, and (not lots) `amenity=parking_space`
  and `tourism=camp_pitch`; a `natural=water` way; a car park with `layer=-1`, `building=yes` and
  `location=underground`; and a `type=multipolygon` relation (`amenity=parking`) with two outer rings and one inner
  ring in the first. All near 47.595 N, 12.975 to 13.0 E. It is also a valid seed (`valid_lots`) of the `osm_read`
  fuzz target.
- `water_only.osm.pbf`: the water way alone, with the same node ids.
- `lot_broken.osm.pbf`: an unclosed `amenity=parking` way and a sound `natural=water` way.
- `water_broken.osm.pbf`: an unclosed `natural=water` way and a sound `amenity=parking` way.

They test `OsmLand::lots`, `OsmLand::skipped_lot_rings` and the `lot` module.

## `dem/mapterhorn_z16_35130_22901.webp`: a Mapterhorn Terrarium tile

One 512 × 512 lossless WebP tile (zoom 16, x 35130, y 22901) from [Mapterhorn](https://mapterhorn.com), over the
Königssee lake surface. Mapterhorn serves it from the Bavarian DGM1 (1 m bare-earth model), about 9 KB.

> Mapterhorn (https://mapterhorn.com), from data of the Bayerische Vermessungsverwaltung
> (www.geodaten.bayern.de), CC BY 4.0

Heights (Terrarium: `R·256 + G + B/256 − 32768`) lie within 603.031 to 603.407 m; pixel (0, 0) is 603.15625 m.
Fetched once with `curl https://tiles.mapterhorn.com/16/35130/22901.webp` (the tests have no network access).

## The fuzz corpus carries these licences

## Shapes in test code taken from OpenStreetMap

`turning_circle()` in `crates/naves-core/tests/roadplace.rs` is the shape of three ways near Berchtesgaden
(ways 28885432, 28885464 and 196249360, as the Berchtesgaden example projects them), rounded to 0.1 m and
moved to (500, 500), with their way and node numbers.

> © OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright

Some seeds in `fuzz/corpus/` are copies, truncated copies or damaged copies of the fixtures above, so they carry the
fixture's licence and attribution, not the project's (`REUSE.toml`): `dem_tile/` (Copernicus DEM), `dem_terrarium/valid` and `dem_terrarium/truncated` (Mapterhorn / Bayerische
Vermessungsverwaltung, CC-BY-4.0), `imagery_tile/`
(Copernicus Sentinel), `landcover_tile/` (ESA WorldCover, CC-BY-4.0), `osm_read/` and `osm_ways/` except
`osm_ways/valid_waterways` and `osm_read/valid_lots` (OpenStreetMap, ODbL-1.0; the two exceptions are the synthetic `waterways.osm.pbf` and `lots.osm.pbf`).
