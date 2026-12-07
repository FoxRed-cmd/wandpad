using System.Text;

namespace Wandpad.HostWindow.Core.Ipc;

/// <summary>
/// The per-user channel name, mirroring the Rust core's
/// <c>single_instance::socket_name</c> exactly.
/// </summary>
public static class HostPipeName
{
    /// <summary>The channel prefix shared with the core.</summary>
    public const string Prefix = "wandpad-host-v1";

    /// <summary>Test-only override of the channel name, as the core reads it.</summary>
    public const string OverrideVariable = "WANDPAD_INSTANCE_NAME";

    /// <summary>The pipe the current OS user's Host core listens on.</summary>
    public static string ForCurrentUser() =>
        Build(
            Environment.GetEnvironmentVariable("USERNAME"),
            Environment.GetEnvironmentVariable(OverrideVariable));

    /// <summary>The pure rule, so it can be tested without touching the environment.</summary>
    public static string Build(string? userName, string? overrideName) =>
        string.IsNullOrEmpty(overrideName)
            ? $"{Prefix}-{SanitizeUser(userName)}"
            : overrideName;

    /// <summary>
    /// ASCII letters and digits lowercased, every other Unicode scalar replaced
    /// with <c>_</c>, an empty name replaced with <c>unknown</c> - the same rule
    /// the Rust core applies to <c>USERNAME</c>.
    /// </summary>
    public static string SanitizeUser(string? userName)
    {
        if (string.IsNullOrEmpty(userName))
        {
            return "unknown";
        }

        var builder = new StringBuilder(userName.Length);
        foreach (var rune in userName.EnumerateRunes())
        {
            if (rune.IsAscii && char.IsAsciiLetterOrDigit((char)rune.Value))
            {
                builder.Append(rune.Value is >= 'A' and <= 'Z'
                    ? (char)(rune.Value + ('a' - 'A'))
                    : (char)rune.Value);
            }
            else
            {
                builder.Append('_');
            }
        }
        return builder.Length == 0 ? "unknown" : builder.ToString();
    }
}
