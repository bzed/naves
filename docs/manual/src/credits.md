<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Credits and data licences

## Elevation data: Copernicus DEM

Náves reads the Copernicus DEM GLO-30 (30 m) elevation model, and its test files contain small crops of it.

> © DLR e.V. 2010-2014 and © Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the
> European Union and ESA; all rights reserved

The Copernicus DEM is free to use under the Copernicus data licence. If you publish a map made from it,
keep this attribution with the map.

## Elevation data: Mapterhorn

`naves dem fetch` downloads the Mapterhorn elevation tiles for the area of the project. Mapterhorn combines
national and regional sources (and Copernicus DEM GLO-30 where nothing finer exists); the sources and their licences
are listed at <https://mapterhorn.com/attribution>.

> Elevation from Mapterhorn (https://mapterhorn.com); source list and licences: https://mapterhorn.com/attribution

If you publish a map made from it, keep this attribution with the map. The fetch writes it next to the file, in
`dem/mapterhorn_dtm.attribution.txt`.

## Land cover: ESA WorldCover

Náves can read ESA WorldCover (10 m land cover classes) to decide the ground surfaces, and its test files contain a
small crop of it.

> © ESA WorldCover project 2021 / Contains modified Copernicus Sentinel data (2021) processed by ESA WorldCover
> consortium

WorldCover is licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). If you publish a map made
from it, keep this attribution with the map (`naves build` writes it to `ATTRIBUTION.txt` in the mod folder).

## Tree cover: Copernicus Tree Cover Density

In Europe `naves treecover fetch` downloads the area of the project from the High Resolution Layer Tree Cover Density
2018 (10 m) of the Copernicus Land Monitoring Service (DOI
[10.2909/486f77da-d605-423e-93a9-680760ab6791](https://doi.org/10.2909/486f77da-d605-423e-93a9-680760ab6791)).

> Generated using European Union's Copernicus Land Monitoring Service information,
> https://doi.org/10.2909/486f77da-d605-423e-93a9-680760ab6791; © European Union, Copernicus Land Monitoring Service
> 2018, European Environment Agency (EEA); changed by Náves

It may be used free of charge, also commercially, under the
[Copernicus Land Monitoring Service data policy](https://land.copernicus.eu/en/data-policy): name the source, say that
the data was changed (Náves turns the unclassified places and the zeros far from any tree into no measurement), and do
not suggest that the European Union endorses your map. The fetch writes this credit into `naves.toml`; `naves build`
treats it like the Hansen one below.

## Tree cover: Hansen Global Forest Change

`naves treecover fetch` downloads the area of the project from the Global Forest Change data, version 1.13 (tree cover of
the year 2000 and the years of forest loss).

> Hansen/UMD/Google/USGS/NASA, Global Forest Change v1.13,
> https://glad.earthengine.app/view/global-forest-change; changed by Náves

The data is licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/): name the source, link the licence
and say that the data was changed (Náves takes out the lost forest and the zeros far from any tree). The fetch writes
this credit into `naves.toml`. `naves build` plants the forests (see
[Vegetation](vegetation.md#measured-tree-cover)) and writes the credit and licence of every listed tree cover
file, used or not, to `ATTRIBUTION.txt` in the mod folder and the mission, with the licence link for CC BY 4.0. A file
of your own with `non_commercial = true` marks the map as for non-commercial use only, in `ATTRIBUTION.txt` and
`mod.cpp`. The publication of the data is Hansen, M. C. et
al. (2013), High-Resolution Global Maps of 21st-Century Forest Cover Change, Science 342: 850-853.

## Plant models: Náves

The two *Pinus mugo* that `naves build` puts into a map (`addons/naves_plants.pbo`, see [Vegetation](vegetation.md)) are
Náves' own work under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/): nobody has to be named, so
`ATTRIBUTION.txt` has no entry for them.

## Map data: OpenStreetMap

Náves can read OpenStreetMap extracts to paint water, rock and built-up areas, and its test files contain a small
crop of them.

> © OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright

The data is licensed under the [Open Database Licence](https://opendatacommons.org/licenses/odbl/1-0/). A map made
from it contains OSM-derived data: if you publish it, keep this attribution with the map, and note that the ODbL
requires the derived database to be shared alike. `naves build` writes the attribution to `ATTRIBUTION.txt` in the
mod folder.

## Satellite images: Copernicus Sentinel-2

Náves can read Sentinel-2 images (10 m) to paint the satellite images of the terrain, and its test files contain a
small crop of one.

> Contains modified Copernicus Sentinel data 2025

Sentinel data is free and open under the [Copernicus data licence](https://sentinels.copernicus.eu/documents/247904/690755/Sentinel_Data_Legal_Notice),
commercial use included. If you publish a map made from it, keep this attribution with the map.

## Weather data: Open-Meteo and ERA5

`naves weather fetch` asks [Open-Meteo](https://open-meteo.com/) for the real monthly weather of the project's place,
and `naves build` bakes it into the weather of the map (see [Weather](weather.md)).

> Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0
>
> Generated using Copernicus Climate Change Service information `<year>`

The values are ERA5-Land (11 km) where the model has the variable, ERA5 otherwise; the second line names the year of
the fetch (`fetched_year` in `[weather.real]`). A map whose table comes from `naves weather fetch` writes both lines to
`ATTRIBUTION.txt` in the mod folder and into the header comment of its mission script
(`scripts/5_Mission/naves_climate.c`); a map without a table carries neither.

A table from anywhere else (hand-made, or from a weather service of your own) is other data, and its credits are
yours: the map then writes one line, `Weather data: <source>`, with the `source` the table names, to `ATTRIBUTION.txt`
and to the script's header. Name the source and its licence there, and keep the terms of that source with the map.

The free Open-Meteo API is for non-commercial use only.
