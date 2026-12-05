// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

// Prepended to a server copy of a built mission's init.c; main() calls NavesMeasure(). See README.md.
void NavesMeasure()
{
	float cell = 4.0;
	int n = 0;
	// cell rule: corners and interior points of cells on a coarse sweep
	for (int gi = 20; gi < 2028; gi += 97)
	{
		for (int gj = 20; gj < 2028; gj += 97)
		{
			float x0 = gi * cell;
			float z0 = gj * cell;
			float h00 = GetGame().SurfaceY(x0, z0);
			float h10 = GetGame().SurfaceY(x0 + cell, z0) - h00;
			float h01 = GetGame().SurfaceY(x0, z0 + cell) - h00;
			float h11 = GetGame().SurfaceY(x0 + cell, z0 + cell) - h00;
			string s = "NCELL " + x0.ToString() + " " + z0.ToString() + " " + h10.ToString() + " " + h01.ToString() + " " + h11.ToString();
			for (int ku = 0; ku < 3; ku++)
			{
				for (int kv = 0; kv < 3; kv++)
				{
					float fu = 0.125 + 0.375 * ku;
					float fv = 0.125 + 0.375 * kv;
					float hs = GetGame().SurfaceY(x0 + fu * cell, z0 + fv * cell) - h00;
					s = s + " " + fu.ToString() + " " + fv.ToString() + " " + hs.ToString();
				}
			}
			Print(s);
		}
	}
	// road pieces: terrain and road surface along each piece's axis
	array<vector> centres = {"4096 0 4096", "3000 0 3000", "5200 0 5200", "3000 0 5200", "5200 0 3000", "2000 0 6000", "6000 0 2000"};
	int pieces = 0;
	foreach (vector c : centres)
	{
		array<Object> objs = new array<Object>;
		GetGame().GetObjectsAtPosition(c, 600, objs, null);
		int here = 0;
		foreach (Object o : objs)
		{
			string shape = o.GetShapeName();
			shape.ToLower();
			if (shape.IndexOf("road") < 0 || shape.IndexOf("bridge") >= 0) continue;
			if (here >= 80) break;
			here++;
			pieces++;
			vector p = o.GetPosition();
			vector d = o.GetDirection();
			string r = "NROAD " + shape + " " + p[0].ToString() + " " + p[1].ToString() + " " + p[2].ToString() + " " + d[0].ToString() + " " + d[2].ToString();
			float t0 = GetGame().SurfaceY(p[0], p[2]);
			for (int m = -24; m <= 24; m++)
			{
				float sx = p[0] + d[0] * m * 0.5;
				float sz = p[2] + d[2] * m * 0.5;
				float tz = GetGame().SurfaceY(sx, sz);
				float rz = GetGame().SurfaceRoadY3D(sx, tz + 3.0, sz, RoadSurfaceDetection.UNDER);
				float tzr = tz - t0;
				float rzr = rz - t0;
				r = r + " " + tzr.ToString() + " " + rzr.ToString();
			}
			Print(r);
		}
	}
	Print("NDONE cells pieces=" + pieces.ToString());
}
