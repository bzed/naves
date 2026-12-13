// Made with Naves: the weather and the temperatures of this map's climate (temperate).
//
// The game picks the mission's WorldData by the lowercased world name, and gives every name it does not know
// Chernarus' weather (vanilla scripts\5_Mission\mission\missionBase.c, InitialiseWorldData). This map is such a
// name: the method below sets the world data of its climate instead, which carries the temperatures, sunrise,
// sunset, snowfall and sandstorm of that climate.
//
// The world data of a climate is taken with one change: it names no player restricted areas. Sakhal's names
// pra/warheadstorage.json, and the game looks for that file under this world's name, which this map does not have
// (an error at every mission start). With enableCfgGameplayFile = 1 the areas of cfggameplay.json apply as before.
//
// Weather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0
// Generated using Copernicus Climate Change Service information 2026
class Naves_berchtesgaden_WorldData : EnochData
{
	const float NAVES_MIN_TEMP = -20.0000;
	const float NAVES_MAX_TEMP = 38.0000;
	const float NAVES_REF_ELEVATION = 610.0000;
	const float NAVES_HEIGHT_SCALE = 0.50000000;
	const float NAVES_WIND_MAX = 20.0000;
	protected float m_NavesHumidity[12];
	protected float m_NavesSnowShare[12];
	protected float m_NavesWindX[12];
	protected float m_NavesWindZ[12];
	protected float m_NavesWindMs[12];
	protected int m_NavesClear[12];
	protected int m_NavesBad[12];
	protected int m_NavesMonth = 1;
	protected bool m_NavesSnow;
	protected bool m_NavesPrecipDecided;

	override TStringArray GetDefaultPRAPaths()
	{
		return null;
	}

	override void Init()
	{
		super.Init();
		m_Sunrise_Jan = 7.7906;
		m_Sunset_Jan = 16.2094;
		m_Sunrise_Jul = 4.0052;
		m_Sunset_Jul = 19.9948;
		m_LongestDayOfYear = 172;
		// an admin's cfggameplay.json arrays win, as in vanilla
		if (!CfgGameplayHandler.GetEnvironmentMinTemps() || CfgGameplayHandler.GetEnvironmentMinTemps().Count() != 12)
		{
			m_MinTemps = {-4.3000,-3.7000,-0.6000,3.1000,7.6000,11.0000,12.8000,12.4000,9.3000,5.2000,0.6000,-3.1000};
		}
		if (!CfgGameplayHandler.GetEnvironmentMaxTemps() || CfgGameplayHandler.GetEnvironmentMaxTemps().Count() != 12)
		{
			m_MaxTemps = {2.1000,4.0000,8.5000,13.4000,18.2000,21.6000,23.4000,22.8000,19.1000,14.2000,7.6000,3.2000};
		}
		m_TemperaturePerHeightReductionModifier = 0;
		m_NavesHumidity = {0.8400,0.7800,0.6400,0.5600,0.5400,0.5200,0.5000,0.5400,0.6400,0.7200,0.8200,0.8600};
		m_NavesSnowShare = {0.6200,0.5500,0.3500,0.1200,0.0200,0.0000,0.0000,0.0000,0.0000,0.0400,0.2800,0.5100};
		m_NavesWindX = {0.9397,0.9063,0.7660,0.5000,0.2588,0.1736,0.3420,0.5000,0.7071,0.8660,0.9397,0.9659};
		m_NavesWindZ = {0.3420,0.4226,0.6428,0.8660,0.9659,0.9848,0.9397,0.8660,0.7071,0.5000,0.3420,0.2588};
		m_NavesWindMs = {4.2000,4.4000,4.8000,4.6000,4.2000,4.0000,3.8000,3.7000,3.9000,4.0000,4.1000,4.3000};
		m_NavesClear = {22,26,28,30,31,32,34,34,30,27,21,20};
		m_NavesBad = {47,50,44,46,40,36,34,35,47,52,48,45};
		NavesUpdateMonth();
	}

	protected void NavesUpdateMonth()
	{
		int year, month, day, hour, minute;
		g_Game.GetWorld().GetDate(year, month, day, hour, minute);
		m_NavesMonth = Math.Clamp(month, 1, 12);
	}

	override void UpdateBaseEnvTemperature(float timeslice)
	{
		super.UpdateBaseEnvTemperature(timeslice);
		NavesUpdateMonth();
	}

	protected float NavesMoistLapse(float t)
	{
		// an admin's cfggameplay.json temperatures bypass the project's validation
		t = Math.Clamp(t, -80.0, 60.0);
		float es = 6.112 * Math.Pow(Math.EULER, 17.62 * t / (243.12 + t));
		float rs = 0.622 * es / (850.0 - es);
		float tk = t + 273.15;
		return 0.98 * (1.0 + 2501000.0 * rs / (287.0 * tk)) / (1.0 + 2501000.0 * 2501000.0 * rs * 0.622 / (1004.0 * 287.0 * tk * tk));
	}

	override float GetBaseEnvTemperature()
	{
		return Math.Clamp(super.GetBaseEnvTemperature(), NAVES_MIN_TEMP, NAVES_MAX_TEMP);
	}

	override float GetBaseEnvTemperatureAtPosition(vector pos)
	{
		float t0 = m_EnvironmentTemperature;
		float hum = Math.Max(m_NavesHumidity[m_NavesMonth - 1], m_Weather.GetOvercast().GetActual());
		float lapse = 0.98 + (NavesMoistLapse(t0) - 0.98) * hum;
		float h = pos[1] / NAVES_HEIGHT_SCALE;
		return Math.Clamp(t0 - lapse * (h - NAVES_REF_ELEVATION) / 100.0, NAVES_MIN_TEMP, NAVES_MAX_TEMP);
	}

	override bool WeatherOnBeforeChange(EWeatherPhenomenon type, float actual, float change, float time)
	{
		int m = m_NavesMonth - 1;
		if (!m_NavesPrecipDecided)
		{
			// the constructor's temperature can be of the engine's start date, not the server's
			m_EnTempUpdated = false;
			UpdateBaseEnvTemperature(0);
			m = m_NavesMonth - 1;
			NavesDecidePrecipitation();
		}
		if (type == EWeatherPhenomenon.RAIN || type == EWeatherPhenomenon.SNOWFALL)
		{
			NavesApplyPrecipitationLimits();
			NavesPrecipitation();
			return true;
		}
		if (type == EWeatherPhenomenon.OVERCAST)
		{
			m_WeatherDefaultSettings.m_ClearWeatherChance = m_NavesClear[m];
			m_WeatherDefaultSettings.m_BadWeatherChance = m_NavesBad[m];
			m_ClearWeatherChance = m_NavesClear[m];
			m_BadWeatherChance = m_NavesBad[m];
			NavesDecidePrecipitation();
		}
		bool result = super.WeatherOnBeforeChange(type, actual, change, time);
		// every vanilla machine re-applies its own limits on each call
		NavesApplyPrecipitationLimits();
		if (type == EWeatherPhenomenon.OVERCAST)
			NavesPrecipitation();
		return result;
	}

	protected void NavesDecidePrecipitation()
	{
		float t = m_EnvironmentTemperature;
		if (t < 0)
			m_NavesSnow = true;
		else if (t > 2)
			m_NavesSnow = false;
		else
			m_NavesSnow = Math.RandomFloat01() < m_NavesSnowShare[m_NavesMonth - 1];
		m_NavesPrecipDecided = true;
	}

	protected void NavesApplyPrecipitationLimits()
	{
		float thr = m_WeatherDefaultSettings.m_RainThreshold;
		if (m_NavesSnow)
		{
			m_Weather.GetRain().SetLimits(0, 0);
			m_Weather.GetSnowfall().SetLimits(0, 1);
			m_Weather.SetSnowfallThresholds(thr, 1.0, 60);
		}
		else
		{
			m_Weather.GetSnowfall().SetLimits(0, 0);
			m_Weather.GetRain().SetLimits(0, 1);
			m_Weather.SetRainThresholds(thr, 1.0, 60);
		}
	}

	protected void NavesPrecipitation()
	{
		WorldDataWeatherSettings s = m_WeatherDefaultSettings;
		WeatherPhenomenon active = m_Weather.GetRain();
		WeatherPhenomenon inactive = m_Weather.GetSnowfall();
		if (m_NavesSnow)
		{
			active = m_Weather.GetSnowfall();
			inactive = m_Weather.GetRain();
		}
		inactive.Set(0, Math.RandomIntInclusive(s.m_RainTimeMin, s.m_RainTimeMax), s.m_RainLengthMin);
		float o = m_Weather.GetOvercast().GetActual();
		float thr = s.m_RainThreshold;
		if (o < thr)
		{
			active.Set(0, Math.RandomIntInclusive(s.m_RainTimeMin, s.m_RainTimeMax), s.m_RainLengthMin);
			return;
		}
		float value = Math.Clamp((o - thr) / Math.Max(1.0 - thr, 0.01), 0.1, 1.0) * Math.RandomFloatInclusive(0.6, 1.0);
		active.Set(value, Math.RandomIntInclusive(s.m_RainTimeMin, s.m_RainTimeMax), Math.RandomIntInclusive(s.m_RainLengthMin, s.m_RainLengthMax));
	}

	protected override void CalculateWind(int newWeather, bool suddenChange, out float magnitude, out float direction)
	{
		// the climate's own wind first: on Nasdara it is what starts the sandstorm
		super.CalculateWind(newWeather, suddenChange, magnitude, direction);
		if (m_IsSandstorm)
			return;
		int m = m_NavesMonth - 1;
		float k = Math.RandomFloatInclusive(0.6, 1.0);
		if (newWeather == WorldDataWeatherConstants.CLEAR_WEATHER)
			k = Math.RandomFloatInclusive(0.4, 0.8);
		else if (newWeather == WorldDataWeatherConstants.BAD_WEATHER)
			k = Math.RandomFloatInclusive(0.9, 1.3);
		magnitude = Math.Clamp(m_NavesWindMs[m] * k, 0.5, NAVES_WIND_MAX);
		direction = Weather.WindDirectionToAngle(Vector(m_NavesWindX[m], 0, m_NavesWindZ[m]));
		direction = Math.WrapFloat(direction + Math.RandomFloatInclusive(-0.4, 0.4), -Math.PI, Math.PI);
	}
};

modded class MissionBase
{
	override void InitialiseWorldData()
	{
		string worldName = "empty";
		g_Game.GetWorldName(worldName);
		worldName.ToLower();
		if (worldName == "berchtesgaden")
		{
			m_WorldData = new Naves_berchtesgaden_WorldData();
			m_DynamicMusicPlayerRegistry = new DynamicMusicPlayerRegistryEnoch();
			return;
		}
		super.InitialiseWorldData();
	}
};
