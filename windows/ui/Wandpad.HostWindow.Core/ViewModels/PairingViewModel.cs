using System.ComponentModel;
using System.Runtime.CompilerServices;
using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// The Pair page's projection of the core's offer, pending request and decisions.
///
/// The view model never starts, cancels, approves or denies anything itself: it
/// asks the core through <see cref="IPairingCommands"/> and then displays the
/// deltas the core broadcasts. Codes and the core's English text are both kept,
/// so the view can translate what it knows and still render an unknown reason.
/// </summary>
public sealed class PairingViewModel : INotifyPropertyChanged
{
    private static readonly string[] PropertyNames =
    [
        nameof(Advertisement),
        nameof(HasAdvertisement),
        nameof(HasOffer),
        nameof(HasLiveOffer),
        nameof(Offer),
        nameof(Uri),
        nameof(Code),
        nameof(CodeDisplay),
        nameof(Host),
        nameof(Port),
        nameof(ManualAddress),
        nameof(HasManualAddress),
        nameof(ExpiresAtUnixMs),
        nameof(SecondsRemaining),
        nameof(IsExpired),
        nameof(Pending),
        nameof(HasPending),
        nameof(Decision),
        nameof(DecisionNotice),
        nameof(HasDecision),
        nameof(Failure),
        nameof(HasFailure),
    ];

    private IPairingCommands? _commands;
    private AdvertisementView? _advertisement;
    private PairingOfferView? _offer;
    private PendingPairingView? _pending;
    private PairingDecision? _decision;
    private string? _lastDecisionKey;
    private Notice? _failure;
    private long _nowUnixMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();

    public PairingViewModel(IPairingCommands? commands = null)
    {
        _commands = commands;
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>The bridge, or a recorder in tests.</summary>
    public IPairingCommands? Commands
    {
        get => _commands;
        set => _commands = value;
    }

    public AdvertisementView? Advertisement => _advertisement;

    public bool HasAdvertisement => _advertisement is not null;

    public PairingOfferView? Offer => _offer;

    public bool HasOffer => _offer is not null;

    public string Uri => _offer?.Uri ?? string.Empty;

    public string Code => _offer?.Code ?? string.Empty;

    public string CodeDisplay => _offer?.CodeDisplay ?? string.Empty;

    public string Host => _offer?.Host ?? _advertisement?.Host ?? string.Empty;

    public int Port => _offer?.Port ?? _advertisement?.Port ?? 0;

    /// <summary>The address and port the phone types on the manual path.</summary>
    public string ManualAddress => HasManualAddress ? $"{Host}:{Port}" : string.Empty;

    public bool HasManualAddress => Host.Length > 0 && Port > 0;

    public long ExpiresAtUnixMs => _offer?.ExpiresAtUnixMs ?? 0;

    /// <summary>Whole seconds left, from the last <see cref="Tick"/>.</summary>
    public long SecondsRemaining
    {
        get
        {
            if (_offer is null)
            {
                return 0;
            }
            var remaining = _offer.ExpiresAtUnixMs - _nowUnixMs;
            return remaining <= 0 ? 0 : (long)Math.Ceiling(remaining / 1000.0);
        }
    }

    /// <summary>True once the countdown reached zero, without waiting for the delta.</summary>
    public bool IsExpired => _offer is not null && _nowUnixMs >= _offer.ExpiresAtUnixMs;

    /// <summary>An offer the window may still show as active.</summary>
    public bool HasLiveOffer => HasOffer && !IsExpired;

    public PendingPairingView? Pending => _pending;

    public bool HasPending => _pending is not null;

    public PairingDecision? Decision => _decision;

    public Notice? DecisionNotice { get; private set; }

    public bool HasDecision => _decision is not null;

    /// <summary>A refused command, as a stable code plus the core's sentence.</summary>
    public Notice? Failure => _failure;

    public bool HasFailure => _failure is not null;

    /// <summary>Take the core's whole state; every section is authoritative.</summary>
    public void ApplyState(HostState state)
    {
        _advertisement = state.Advertisement;
        _offer = state.PairingOffer;
        _pending = state.PairingPending;
        _nowUnixMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();

        if (state.LastPairingDecision is { } decision)
        {
            var key = $"{decision.Id}|{decision.Approved}|{decision.ReasonCode}|{decision.Reason}";
            if (key != _lastDecisionKey)
            {
                _lastDecisionKey = key;
                _decision = decision;
                DecisionNotice = DecisionOf(decision);
            }
        }

        RaiseAll();
    }

    /// <summary>
    /// Move the countdown. Called by the page's timer, so the code and countdown
    /// stay live between deltas and stop at zero.
    /// </summary>
    public void Tick(DateTimeOffset now)
    {
        var nowUnixMs = now.ToUnixTimeMilliseconds();
        if (nowUnixMs == _nowUnixMs)
        {
            return;
        }
        _nowUnixMs = nowUnixMs;
        Raise(nameof(SecondsRemaining));
        Raise(nameof(IsExpired));
        Raise(nameof(HasLiveOffer));
    }

    /// <summary>Ask the core for a new one-time offer.</summary>
    public Task NewCodeAsync(CancellationToken cancellationToken = default) =>
        RunAsync(commands => commands.StartPairingAsync(cancellationToken));

    /// <summary>Ask the core to end the current offer.</summary>
    public Task CancelAsync(CancellationToken cancellationToken = default) =>
        RunAsync(commands => commands.CancelPairingAsync(cancellationToken));

    /// <summary>Approve the pending request; the core grants its own capabilities.</summary>
    public Task AllowAsync(CancellationToken cancellationToken = default)
    {
        var pending = _pending;
        return pending is null
            ? Task.CompletedTask
            : RunAsync(commands => commands.ApprovePairingAsync(pending.Id, cancellationToken));
    }

    /// <summary>Deny the pending request with the reason the phone receives.</summary>
    public Task DenyAsync(
        string reason = "denied_by_user",
        CancellationToken cancellationToken = default)
    {
        var pending = _pending;
        return pending is null
            ? Task.CompletedTask
            : RunAsync(commands => commands.DenyPairingAsync(pending.Id, reason, cancellationToken));
    }

    public void ClearFailure()
    {
        if (_failure is null)
        {
            return;
        }
        _failure = null;
        Raise(nameof(Failure));
        Raise(nameof(HasFailure));
    }

    private async Task RunAsync(Func<IPairingCommands, Task<CommandResult>> run)
    {
        var commands = _commands;
        if (commands is null)
        {
            return;
        }

        var result = await run(commands);
        _failure = result.Ok
            ? null
            : Notice.Plain(result.Code ?? "pairing_failed", result.Message ?? string.Empty);
        Raise(nameof(Failure));
        Raise(nameof(HasFailure));
    }

    private static Notice DecisionOf(PairingDecision decision)
    {
        var message = decision.Approved
            ? $"{decision.ClientName} is paired"
            : decision.Reason ?? string.Empty;
        return new Notice(
            decision.ReasonCode,
            message,
            new Dictionary<string, string> { ["clientName"] = decision.ClientName });
    }

    private void RaiseAll()
    {
        foreach (var name in PropertyNames)
        {
            Raise(name);
        }
    }

    private void Raise([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
