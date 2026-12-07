using System.Globalization;
using Microsoft.Windows.ApplicationModel.Resources;
using Wandpad.HostWindow.Core.Ipc;

namespace Wandpad.HostWindow;

/// <summary>
/// The view layer's one door to the `.resw` table. Codes come from the core
/// library; this class turns them into localized strings and falls back to the
/// core's English text when a code has no resource yet.
/// </summary>
internal static class ResourceText
{
    private static readonly ResourceLoader Loader = new();

    public static string Get(string key) => Load(key, key);

    /// <summary>The resource for a known key, or the supplied fallback text.</summary>
    public static string GetOr(string? key, string fallback) =>
        string.IsNullOrEmpty(key) ? fallback : Load(key, fallback);

    /// <summary>The resource for a key, or <c>null</c> when this build has none.</summary>
    public static string? Lookup(string key) => LookupOrNull(key);

    /// <summary>
    /// Render a code-bearing notice: a known resource is formatted with the
    /// notice's parameters, and an unknown code falls back to the core's
    /// English sentence.
    /// </summary>
    public static string Notice(Notice notice, string? key)
    {
        if (string.IsNullOrEmpty(key))
        {
            return notice.Message;
        }
        object?[] values = notice.Params is null
            ? Array.Empty<object?>()
            : notice.Params.Values.Cast<object?>().ToArray();
        return values.Length == 0 ? Load(key, notice.Message) : Format(key, values);
    }

    /// <summary>
    /// MRT Core throws when a key is absent from the PRI. A missing string is a
    /// display problem, not a reason to lose the window, so the caller's
    /// fallback is used instead.
    /// </summary>
    private static string Load(string key, string fallback) =>
        LookupOrNull(key) ?? fallback;

    private static string? LookupOrNull(string key)
    {
        try
        {
            var text = Loader.GetString(key);
            return string.IsNullOrEmpty(text) ? null : text;
        }
        catch (Exception error) when (error is System.Runtime.InteropServices.COMException
                                        or ArgumentException)
        {
            return null;
        }
    }

    public static string Format(string key, params object?[] arguments) =>
        string.Format(CultureInfo.CurrentCulture, Get(key), arguments);
}
