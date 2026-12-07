using System.Globalization;
using Wandpad.HostWindow.Core.Ipc;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// Turns a core notice into text: a known resource key wins, its parameters are
/// substituted, and the core's English message is the fallback for any code
/// this window does not know yet.
/// </summary>
public static class NoticeFormatter
{
    public static string Format(Notice notice, Func<string, string?> resource)
    {
        var key = ResourceKeys.Notice(notice.Code);
        var template = key is null ? null : resource(key);
        if (string.IsNullOrEmpty(template))
        {
            return notice.Message;
        }
        if (notice.Params is not { Count: > 0 } parameters)
        {
            return template;
        }
        try
        {
            return string.Format(
                CultureInfo.CurrentCulture,
                template,
                parameters.Values.Cast<object?>().ToArray());
        }
        catch (FormatException)
        {
            // A translation with a bad placeholder must not lose the message.
            return notice.Message;
        }
    }
}
