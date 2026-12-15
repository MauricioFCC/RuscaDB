// RuscaDB .NET binding (SPEC-0247).
namespace RuscaDb;

/// <summary>Wrapper P/Invoke sobre el C-ABI de RuscaDB.</summary>
public static class RuscaDb
{
    /// <summary>Hash canonico de la fixture "ruscadb|1|a".</summary>
    public const ulong ConformanceHash = 8834696859336893251UL;

    public static string Version() => "0.1.0";
}
