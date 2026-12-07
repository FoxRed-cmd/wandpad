using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.ViewModels;
using Windows.System;

namespace Wandpad.HostWindow.Views;

/// <summary>
/// The Settings page: a projection of the core's accepted config. Every edit is
/// a field-level set; the value shown on screen is whatever the core echoes.
/// </summary>
public sealed partial class SettingsPage : Page
{
    private readonly SettingsViewModel _settings = ((App)Application.Current).Settings;
    private readonly List<string> _layouts = [.. SettingsViewModel.HostLayouts];
    private bool _rendering;
    private bool _sensitivityInteracting;

    public SettingsPage()
    {
        InitializeComponent();
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        _settings.PropertyChanged += OnSettingsChanged;
        LayoutBox.ItemsSource = _layouts;
        Render();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e) =>
        _settings.PropertyChanged -= OnSettingsChanged;

    private void OnSettingsChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (DispatcherQueue.HasThreadAccess)
        {
            Render();
        }
        else
        {
            DispatcherQueue.TryEnqueue(Render);
        }
    }

    private void Render()
    {
        _rendering = true;
        try
        {
            PortBox.Value = _settings.DisplayedPort;
            LivePortText.Text = ResourceText.Format("SettingsPortLive", _settings.LivePort);
            RestartRequiredText.Visibility = _settings.RestartRequired
                ? Visibility.Visible
                : Visibility.Collapsed;
            OverridePortText.Visibility = _settings.UsesPortOverride
                ? Visibility.Visible
                : Visibility.Collapsed;
            if (_settings.OverridePort is { } overridePort)
            {
                OverridePortText.Text = ResourceText.Format("SettingsPortOverrideValue", overridePort);
            }

            if (_settings.Accepted is not null
                && Math.Abs(SensitivitySlider.Value - _settings.DisplayedSensitivity) > 0.0001)
            {
                SensitivitySlider.Value = _settings.DisplayedSensitivity;
            }
            SensitivityValueText.Text = ResourceText.Format(
                "SettingsSensitivityValue",
                _settings.DisplayedSensitivity);

            if (_settings.Accepted is not null
                && !_layouts.Contains(_settings.DisplayedHostLayout))
            {
                // Show the core's value even if it is a layout this build did
                // not list; never silently blank the choice.
                _layouts.Add(_settings.DisplayedHostLayout);
                LayoutBox.ItemsSource = null;
                LayoutBox.ItemsSource = _layouts;
            }
            if (LayoutBox.SelectedItem as string != _settings.DisplayedHostLayout)
            {
                LayoutBox.SelectedItem = _settings.DisplayedHostLayout;
            }

            AutostartSwitch.IsOn = _settings.DisplayedAutostart;
            AutostartSwitch.IsEnabled = !_settings.AutostartApplying;
            AutostartProgress.IsActive = _settings.AutostartApplying;
            AutostartStatusText.Text = _settings.AutostartApplying
                ? ResourceText.Get("SettingsAutostartApplying")
                : ResourceText.Get("SettingsAutostartHint");

            var failure = _settings.AutostartFailureMessage;
            AutostartBar.IsOpen = failure is not null;
            if (failure is not null)
            {
                AutostartBar.Message = ResourceText.Format("SettingsAutostartFailed", failure);
            }

            StartMinimizedSwitch.IsOn = _settings.DisplayedStartMinimized;

            ConfigErrorBar.IsOpen = _settings.HasError;
            if (_settings.LastErrorCode is { } code && _settings.LastErrorMessage is { } message)
            {
                ConfigErrorBar.Message = NoticeFormatter.Format(
                    Notice.Plain(code, message),
                    ResourceText.Lookup);
            }

            if (_settings.ConfigWarning is { } warning)
            {
                ConfigWarningBar.Message = NoticeFormatter.Format(warning, ResourceText.Lookup);
                ConfigWarningBar.IsOpen = true;
            }
            else
            {
                ConfigWarningBar.IsOpen = false;
            }
        }
        finally
        {
            _rendering = false;
        }
    }

    private void PortBox_ValueChanged(NumberBox sender, NumberBoxValueChangedEventArgs args)
    {
        if (_rendering || double.IsNaN(args.NewValue))
        {
            return;
        }
        var port = (int)args.NewValue;
        if (port is >= 1 and <= 65535)
        {
            _settings.SetPortOptimistic(port);
        }
    }

    private async void PortBox_LostFocus(object sender, RoutedEventArgs e) =>
        await CommitPortAsync();

    private async void PortBox_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            await CommitPortAsync();
        }
    }

    private async Task CommitPortAsync()
    {
        if (double.IsNaN(PortBox.Value))
        {
            return;
        }
        var port = (int)PortBox.Value;
        if (port is < 1 or > 65535)
        {
            return;
        }
        _settings.SetPortOptimistic(port);
        if (((App)Application.Current).Bridge is { } bridge)
        {
            await bridge.SetAsync(ConfigFields.Port, port);
        }
    }

    private void SensitivitySlider_ValueChanged(
        object sender,
        Microsoft.UI.Xaml.Controls.Primitives.RangeBaseValueChangedEventArgs e)
    {
        // A programmatic value (snapshot, ack or the initial XAML minimum) is
        // not a drag. Only a value that follows a real pointer/key press is
        // remembered as a draft, so an echo can never become a pending set.
        if (_rendering || !_sensitivityInteracting)
        {
            return;
        }
        _settings.DraftSensitivity(e.NewValue);
    }

    private void SensitivitySlider_PointerPressed(object sender, PointerRoutedEventArgs e) =>
        _sensitivityInteracting = true;

    private async void SensitivitySlider_PointerReleased(
        object sender,
        PointerRoutedEventArgs e) => await EndSensitivityInteractionAsync();

    private async void SensitivitySlider_PointerCaptureLost(
        object sender,
        PointerRoutedEventArgs e) => await EndSensitivityInteractionAsync();

    private async void SensitivitySlider_LostFocus(object sender, RoutedEventArgs e) =>
        await EndSensitivityInteractionAsync();

    private void SensitivitySlider_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key is VirtualKey.Left or VirtualKey.Right or VirtualKey.Up or VirtualKey.Down
            or VirtualKey.PageUp or VirtualKey.PageDown or VirtualKey.Home or VirtualKey.End)
        {
            _sensitivityInteracting = true;
        }
    }

    private async void SensitivitySlider_KeyUp(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key is VirtualKey.Left or VirtualKey.Right or VirtualKey.Up or VirtualKey.Down
            or VirtualKey.PageUp or VirtualKey.PageDown or VirtualKey.Home or VirtualKey.End)
        {
            await EndSensitivityInteractionAsync();
        }
    }

    private async Task EndSensitivityInteractionAsync()
    {
        _sensitivityInteracting = false;
        await CommitSensitivityAsync();
    }

    private async Task CommitSensitivityAsync()
    {
        if (((App)Application.Current).Bridge is not { } bridge)
        {
            return;
        }
        await _settings.CommitSensitivityAsync(
            (field, value) => bridge.SetAsync(field, value));
    }

    private async void LayoutBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_rendering || LayoutBox.SelectedItem is not string layout)
        {
            return;
        }
        _settings.SetHostLayoutOptimistic(layout);
        if (((App)Application.Current).Bridge is { } bridge)
        {
            await bridge.SetAsync(ConfigFields.HostLayout, layout);
        }
    }

    private async void AutostartSwitch_Toggled(object sender, RoutedEventArgs e)
    {
        if (_rendering)
        {
            return;
        }
        var enabled = AutostartSwitch.IsOn;
        _settings.SetAutostartOptimistic(enabled);
        AutostartSwitch.IsEnabled = false;
        if (((App)Application.Current).Bridge is { } bridge)
        {
            await bridge.SetAsync(ConfigFields.Autostart, enabled);
        }
    }

    private async void StartMinimizedSwitch_Toggled(object sender, RoutedEventArgs e)
    {
        if (_rendering)
        {
            return;
        }
        var minimized = StartMinimizedSwitch.IsOn;
        _settings.SetStartMinimizedOptimistic(minimized);
        if (((App)Application.Current).Bridge is { } bridge)
        {
            await bridge.SetAsync(ConfigFields.StartMinimized, minimized);
        }
    }
}
