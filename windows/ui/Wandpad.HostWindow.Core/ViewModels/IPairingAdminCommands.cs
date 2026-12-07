using Wandpad.HostWindow.Core.Bridge;

namespace Wandpad.HostWindow.Core.ViewModels;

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
