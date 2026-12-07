using Microsoft.UI.Dispatching;
using Wandpad.HostWindow.Core.Consent;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow;

/// <summary>
/// Marshals state from the bridge's reader thread to the UI thread. The core
/// library stays UI-free; only this adapter knows about a dispatcher.
/// </summary>
internal sealed class DispatcherSink(
    StatusViewModel status,
    SettingsViewModel settings,
    PairingViewModel pairings,
    TakeoverViewModel takeovers,
    ClientsViewModel clients,
    DialogCoordinator dialogs,
    DispatcherQueue dispatcher) : IHostStateSink, IHostMessageSink
{
    public void ApplyState(HostState state) =>
        dispatcher.TryEnqueue(() =>
        {
            status.ApplyState(state);
            settings.ApplyState(state);
            pairings.ApplyState(state);
            takeovers.ApplyState(state);
            clients.ApplyState(state);
            dialogs.ApplyState(state);
        });

    public void ApplyConnection(HostConnectionStatus connection) =>
        dispatcher.TryEnqueue(() => status.ApplyConnection(connection));

    public void ApplyMessage(HostMessage message) =>
        dispatcher.TryEnqueue(() => settings.ApplyMessage(message));
}
