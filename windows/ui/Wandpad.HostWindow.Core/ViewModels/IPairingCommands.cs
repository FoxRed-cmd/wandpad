using Wandpad.HostWindow.Core.Bridge;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// The pairing commands a Pairing view model may send. The WinUI bridge
/// implements it; tests supply a recorder, so no pipe or XAML is needed.
/// </summary>
public interface IPairingCommands
{
    Task<CommandResult> StartPairingAsync(CancellationToken cancellationToken = default);

    Task<CommandResult> CancelPairingAsync(CancellationToken cancellationToken = default);

    Task<CommandResult> ApprovePairingAsync(
        string id,
        CancellationToken cancellationToken = default);

    Task<CommandResult> DenyPairingAsync(
        string id,
        string? reason = "denied_by_user",
        CancellationToken cancellationToken = default);
}
