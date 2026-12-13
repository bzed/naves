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
class Naves_berchtesgaden_WorldData : EnochData
{
	override TStringArray GetDefaultPRAPaths()
	{
		return null;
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
