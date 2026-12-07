namespace Wandpad.HostWindow.Core.Bridge;

/// <summary>
/// The typed outcome of one command sent to the core. A refusal carries the
/// core's stable code and its English sentence so the window can render its
/// own wording and fall back to the core's text for an unknown code.
/// </summary>
public sealed record CommandResult(bool Ok, string? Code = null, string? Message = null)
{
    /// <summary>The core accepted the command.</summary>
    public static readonly CommandResult Success = new(true);

    /// <summary>The core refused the command with a displayable reason.</summary>
    public static CommandResult Refused(string code, string message) => new(false, code, message);

    /// <summary>The channel ended before a reply arrived.</summary>
    public static CommandResult Stopped() =>
        new(false, "host_stopped", "the Host closed the channel before replying");
}
