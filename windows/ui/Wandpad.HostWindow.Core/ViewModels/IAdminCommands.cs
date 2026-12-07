using Wandpad.HostWindow.Core.Bridge;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// The takeover Allow/Deny commands a view model may send. The WinUI bridge
/// implements it; tests supply a recorder, so no pipe or XAML is needed.
/// </summary>
public interface ITakeoverCommands
{
    Task<CommandResult> AllowTakeoverAsync(
        string id,
        CancellationToken cancellationToken = default);

    Task<CommandResult> DenyTakeoverAsync(
        string id,
        string? reason = null,
        CancellationToken cancellationToken = default);
}

/// <summary>
/// The saved-Pairing commands the Clients page may send. Revoke never acts on
/// its own: the caller first asks for confirmation, then sends the id.
/// </summary>
public interface IPairingAdminCommands
{
    Task<CommandResult> RevokePairingAsync(
        string id,
        CancellationToken cancellationToken = default);
}
