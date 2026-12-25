using System;
using System.Diagnostics.CodeAnalysis;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Windows.Forms;
using MusicBeePlugin.Ffi;
using MusicBeePlugin.Host;
using MusicBeePlugin.Settings;
using FfiGen = MusicBeePlugin.Ffi.Generated;

namespace MusicBeePlugin
{
#pragma warning disable CA1001 // Types that own disposable fields should be disposable
    public partial class Plugin
#pragma warning restore CA1001 // Types that own disposable fields should be disposable
    {
        private readonly PluginInfo _about = new PluginInfo();

        /// <summary>
        ///     The mb api interface.
        /// </summary>
        private MusicBeeApiInterface _api;

        /// <summary>
        ///     The hand-wired composition root (providers + services + FFI bridge).
        /// </summary>
        private PluginHost _host;

        /// <summary>The preferences panel, built lazily in <see cref="Configure" />.</summary>
        private ConfigurationPanel _configPanel;

        /// <summary>
        ///     The Tools submenu, kept so an uninstall can take it back out.
        ///     MusicBee hands the item back when it is added and never removes it
        ///     itself, so without this the entry stays in the menu - pointing at a
        ///     plugin that is gone - until MusicBee is restarted.
        /// </summary>
        private ToolStripItem _menuItem;

        /// <summary>Plugin version string, shown in the preferences panel.</summary>
        private string _version;

        /// <summary>
        ///     The version this build actually is, prerelease suffix included.
        /// </summary>
        /// <remarks>
        ///     <para>
        ///         Not <c>AssemblyVersion</c>: MSBuild strips the suffix from it, so a
        ///         <c>1.5.0-beta.1</c> build reports <c>1.5.0.0</c> - identical to the
        ///         final release as far as the updater's comparison is concerned. A
        ///         beta would then never be offered anything, including the release it
        ///         is a beta of, which defeats the point of shipping one.
        ///         <c>AssemblyInformationalVersion</c> keeps the whole string.
        ///     </para>
        ///     <para>
        ///         Build metadata (<c>+&lt;sha&gt;</c>, which the SDK appends when
        ///         source revision is included) is cut: semver ignores it in
        ///         comparisons, and it is noise in the panel's footer.
        ///     </para>
        ///     <para>
        ///         This does not reach the V4 wire. <c>pluginversion</c> there is
        ///         pinned to 1.4.1.0 by the protocol layer, because the iOS client
        ///         changes its behaviour based on it.
        ///     </para>
        /// </remarks>
        private static string ProductVersion(Version assemblyVersion)
        {
            try
            {
                var informational = Assembly
                    .GetExecutingAssembly()
                    .GetCustomAttribute<AssemblyInformationalVersionAttribute>()
                    ?.InformationalVersion;

                if (!string.IsNullOrWhiteSpace(informational))
                {
                    var plus = informational.IndexOf('+');
                    return plus >= 0 ? informational.Substring(0, plus) : informational;
                }
            }
            catch (Exception)
            {
                // Fall through to the assembly version below; a plugin that cannot
                // read its own metadata should still load.
            }

            return assemblyVersion.ToString();
        }

        /// <summary>
        ///     This function initialized the Plugin.
        /// </summary>
        /// <param name="apiInterfacePtr"></param>
        /// <returns></returns>
        public PluginInfo Initialise(IntPtr apiInterfacePtr)
        {
            // MusicBee calls this directly; an exception escaping here would take
            // the host down. The whole body is guarded so a failure leaves the
            // plugin degraded (remote off) but MusicBee running, returning the
            // (field-initialized) _about either way.
            try
            {
                _api = new MusicBeeApiInterface();
                _api.Initialise(apiInterfacePtr);

                var version = Assembly.GetExecutingAssembly().GetName().Version;
                _version = ProductVersion(version);

                _about.PluginInfoVersion = PluginInfoVersion;
                _about.Name = "MusicBee Remote: Plugin";
                _about.Description = "Remote Control for server to be used with android application.";
                _about.Author = "Konstantinos Paparas (aka Kelsos)";
                _about.TargetApplication = "MusicBee Remote";
                _about.Type = PluginType.General;
                _about.VersionMajor = Convert.ToInt16(version.Major);
                _about.VersionMinor = Convert.ToInt16(version.Minor);
                _about.Revision = Convert.ToInt16(version.Build);
                _about.MinInterfaceVersion = MinInterfaceVersion;
                _about.MinApiRevision = MinApiRevision;
                // PlayerEvents drives the now-playing broadcasts; TagEvents
                // delivers the library changes the Scanner reacts to, so a tag or
                // artwork edit refreshes the caches without a restart. DownloadEvents
                // brings the Inbox adds the media domain re-lists on.
                _about.ReceiveNotifications =
                    ReceiveNotificationFlags.PlayerEvents | ReceiveNotificationFlags.TagEvents
                    | ReceiveNotificationFlags.DownloadEvents;
                // Non-zero height tells MusicBee this plugin has a preferences panel;
                // MusicBee then calls Configure(panelHandle) to populate it. The panel
                // now holds only a Configure button, so it needs little room.
                _about.ConfigurationPanelHeight = 120;

                if (_api.ApiRevision < MinApiRevision)
                {
                    ReportUnsupportedHost(_api.ApiRevision);
                    return _about;
                }

                InitializeHost();

                AddToolsMenu();
            }
            catch (Exception ex)
            {
                LogToFallback("FATAL: Plugin Initialise failed", ex);
            }

            return _about;
        }

        /// <summary>
        ///     Open the settings window (shared by the Configure button and the
        ///     Tools menu entry). No-op if the host failed to start.
        /// </summary>
        private void OpenSettingsDialog()
        {
            if (_host == null)
                return;

            // Invoked by MusicBee (Tools-menu callback) and by the Configure
            // button; guard so a window-construction failure never escapes to the
            // host. SettingsWindow owns the single instance and shows it modeless,
            // so MusicBee stays usable while it is open.
            try
            {
                SettingsWindow.Open(_host, _version);
            }
            catch (Exception ex)
            {
                LogToFallback("Settings window failed", ex);
            }
        }

        /// <summary>
        ///     A "MusicBee Remote" submenu under Tools: Settings opens the same
        ///     dialog as the Configure button, Party Mode its own window.
        /// </summary>
        /// <remarks>
        ///     MusicBee's API adds one item per call and does not read a nested
        ///     path as a submenu, so the two entries are added to the item it
        ///     returns.
        /// </remarks>
        private void AddToolsMenu()
        {
            _menuItem = _api.MB_AddMenuItem("mnuTools/MusicBee Remote", null, (sender, args) => { });
            if (!(_menuItem is ToolStripMenuItem submenu))
                return;
            submenu.DropDownItems.Add("Settings", null, (sender, args) => OpenSettingsDialog());
            submenu.DropDownItems.Add("Party Mode", null, (sender, args) => OpenPartyMode());
        }

        /// <summary>
        ///     Open the setup wizard if setup is due, on MusicBee's UI thread.
        ///
        ///     Queued rather than shown inline: <c>PluginStartup</c> may arrive off
        ///     the UI thread, and MusicBee's own startup is never held up waiting
        ///     for a window.
        /// </summary>
        private void OpenSetupIfDue()
        {
            var host = _host;
            RunOnUi("Setup wizard", () => SetupWindow.OpenIfDue(host));
        }

        /// <summary>Shows or clears the auto-shutdown warning as the core's timer changes.</summary>
        private void OnCoreEvent(FfiGen.HostEventType type)
        {
            var host = _host;
            if (type != FfiGen.HostEventType.AutoShutdownChanged || host == null) return;
            RunOnUi("Auto-shutdown warning", () => AutoShutdownDialog.Sync(host));
        }

        /// <summary>Queues <paramref name="action" /> on MusicBee's UI thread, logging what it throws.</summary>
        private void RunOnUi(string what, Action action)
        {
            try
            {
                var ui = UiControl();
                if (ui == null)
                {
                    LogToFallback(what, "no MusicBee window to run it on");
                    return;
                }

                ui.BeginInvoke(new Action(() =>
                {
                    try
                    {
                        action();
                    }
                    catch (Exception ex)
                    {
                        LogToFallback(what + " failed", ex);
                    }
                }));
            }
            catch (Exception ex)
            {
                LogToFallback(what + " could not be queued", ex);
            }
        }

        /// <summary>A live control on MusicBee's UI thread: the menu our Tools entry sits in, or an open form.</summary>
        private Control UiControl()
        {
            for (var item = _menuItem; item != null; item = item.OwnerItem)
            {
                var owner = item.Owner;
                if (owner != null && owner.IsHandleCreated) return owner;
            }

            return Application.OpenForms.Cast<Form>().FirstOrDefault(form => form.IsHandleCreated);
        }

        /// <summary>Open the Party Mode window. No-op if the host failed to start.</summary>
        private void OpenPartyMode()
        {
            if (_host == null)
                return;

            try
            {
                PartyModeWindow.Open(_host);
            }
            catch (Exception ex)
            {
                LogToFallback("Party Mode window failed", ex);
            }
        }

        /// <summary>
        ///     Builds the composition root and boots the Rust core. Wrapped in a
        ///     catch-all so a startup failure leaves the plugin degraded (remote
        ///     off) rather than crashing MusicBee.
        /// </summary>
        private void InitializeHost()
        {
            try
            {
                _host = new PluginHost(_api, _api.Setting_GetPersistentStoragePath(), _version);
                _host.CoreEvent += OnCoreEvent;
                _host.Start();
            }
            catch (Exception ex)
            {
                // Log the error to a fallback location and ensure the plugin
                // never crashes MusicBee.
                LogToFallback("FATAL: Plugin initialization failed", ex);

                // Ensure _host is null so other methods handle it gracefully.
                _host = null;
            }
        }

        /// <summary>
        ///     Best-effort error log to a fallback file, used by the MusicBee-facing
        ///     entry points so a failure is recorded but never propagates into the
        ///     host. Swallows its own errors (including a missing/failed API).
        /// </summary>
        private void LogToFallback(string context, Exception ex)
        {
            LogToFallback(context, ex.ToString());
        }

        /// <summary>
        ///     As <see cref="LogToFallback(string, Exception)" />, for a condition that
        ///     is not an exception. The core's own log does not exist yet at this
        ///     point - it is created by the host - so this file is the only place an
        ///     early refusal can be recorded.
        /// </summary>
        private void LogToFallback(string context, string detail)
        {
            try
            {
                var fallbackPath = Path.Combine(
                    _api.Setting_GetPersistentStoragePath(),
                    "mb_remote",
                    "initialization_error.log");
                Directory.CreateDirectory(Path.GetDirectoryName(fallbackPath));
                File.AppendAllText(fallbackPath,
                    $"[{DateTime.UtcNow:yyyy-MM-ddTHH:mm:ss.ffffffZ}] {context}: {detail}\n");
            }
            catch
            {
                // If logging fails, continue silently to prevent MusicBee crash.
            }
        }

        /// <summary>
        ///     Explains a MusicBee too old to run this plugin, in the two places
        ///     someone will actually look.
        /// </summary>
        /// <remarks>
        ///     Without this the refusal is completely silent: the plugin still appears
        ///     in MusicBee's plugin list because <c>_about</c> is populated, but no
        ///     server starts, Configure does nothing (there is no host to configure),
        ///     and no log is written anywhere - the core's log does not exist because
        ///     the host was never created. That is the hardest possible support case,
        ///     so the description carries the reason to where the user is already
        ///     looking, and the fallback file carries it to where a bug report can
        ///     find it.
        /// </remarks>
        private void ReportUnsupportedHost(short apiRevision)
        {
            var reason =
                $"Disabled: needs MusicBee API revision {MinApiRevision} or newer, but this MusicBee reports {apiRevision}. Update MusicBee from https://getmusicbee.com";

            _about.Description = reason;
            LogToFallback("Unsupported MusicBee version", reason);
        }

        /// <summary>
        ///     Creates the MusicBee plugin Configuration panel.
        /// </summary>
        /// <param name="panelHandle">
        ///     The panel handle.
        /// </param>
        /// <returns>
        ///     The <see cref="bool" />.
        /// </returns>
        public bool Configure(IntPtr panelHandle)
        {
            // The core owns settings; the panel reads/writes them over the FFI.
            if (_host == null || panelHandle == IntPtr.Zero)
                return false;

            // MusicBee calls this directly; guard so a panel-construction failure
            // returns false instead of propagating into the host.
            try
            {
                var panel = Control.FromHandle(panelHandle);
                if (panel == null)
                    return false;

                _configPanel = new ConfigurationPanel(_host, _version);
                _configPanel.AttachTo(panel);
                return true;
            }
            catch (Exception ex)
            {
                LogToFallback("Configure panel failed", ex);
                return false;
            }
        }

        /// <summary>
        ///     Called when MusicBee closes or the plugin is disabled.
        /// </summary>
        /// <param name="reason">The reason for closing.</param>
        public void Close(PluginCloseReason reason)
        {
            // MusicBee calls this on its way out; an exception escaping here is a
            // crash dialog on exit, after the user has already asked to leave.
            try
            {
                // Before the host goes: the windows poll the core on a timer, so
                // they must not outlive what they read through.
                SettingsWindow.CloseIfOpen();
                PartyModeWindow.CloseIfOpen();
                SetupWindow.CloseIfOpen();
                _host?.Dispose();
            }
            catch (Exception ex)
            {
                LogToFallback("Plugin Close failed", ex);
            }
            finally
            {
                _host = null;
            }
        }

        /// <summary>
        ///     Cleans up after the plugin when the user removes it from MusicBee's
        ///     Preferences: the two files MusicBee will not remove, and the stored
        ///     settings, caches and logs.
        /// </summary>
        /// <remarks>
        ///     MusicBee deletes mb_remote.dll - the assembly it loaded - and does so at
        ///     its next start, not now. It has never heard of mbrc_core.dll or
        ///     mbrc-helper.exe beside it, so removing those is ours to do, and the core
        ///     cannot be deleted while it is mapped into this process. Hence the order:
        ///     stop the core, stop logging through it, unmap it, then delete.
        /// </remarks>
        public void Uninstall()
        {
            // Before anything else, because it costs nothing and buys time: the
            // core's cover build is minutes of blocking work on a first run, and
            // disposing the host below waits for it. Everything between here and
            // there is time the build spends stopping instead.
            _host?.BeginStopping();
            var cleanup = PluginHost.RemoveFirewallRules(true);
            if (cleanup != FirewallStates.FixDone)
                MessageBox.Show($"Firewall cleanup incomplete ({cleanup}). Check MusicBee Remote rules in Windows Firewall.",
                    "MusicBee Remote", MessageBoxButtons.OK, MessageBoxIcon.Warning);

            // The entry is the one visible trace of the plugin, so it goes early:
            // leaving it until after the teardown means it points at nothing for
            // as long as that takes.
            RemoveMenuItem();

            try
            {
                SettingsWindow.CloseIfOpen();
                PartyModeWindow.CloseIfOpen();
                SetupWindow.CloseIfOpen();
                _host?.Dispose();
            }
            catch (Exception ex)
            {
                LogToFallback("Plugin Uninstall: host teardown failed", ex);
            }
            finally
            {
                _host = null;
            }

            // Every log line through FfiLogger is a call into the core, so this has
            // to come before the unload and stay off afterwards.
            FfiLogger.MarkUnavailable();
            RemoveInstalledFiles();

            // Last, so that anything the steps above recorded is still removed with
            // it: LogToFallback writes into this directory.
            try
            {
                var settingsFolder = Path.Combine(
                    _api.Setting_GetPersistentStoragePath(),
                    "mb_remote");
                if (Directory.Exists(settingsFolder))
                    Directory.Delete(settingsFolder, true);
            }
            catch
            {
                // Best-effort cleanup; never throw out of Uninstall.
            }
        }

        /// <summary>
        ///     Everything the plugin put in MusicBee's Plugins folder except
        ///     mb_remote.dll, which MusicBee deletes itself. Named so that each one
        ///     is unmistakably ours: nothing here can be a MusicBee file or another
        ///     plugin's.
        /// </summary>
        private static readonly string[] InstalledFiles =
        {
            "mbrc-helper.exe", "MBRC_LICENSE.txt", "MBRC_README.txt",
        };

        /// <summary>
        ///     Takes the Tools entry back out of the menu it was added to.
        ///     MusicBee returns the item when it is added and offers no way to remove
        ///     one, so this goes through the item's own owner. Never throws: an
        ///     uninstall that fails here has still uninstalled everything else.
        /// </summary>
        private void RemoveMenuItem()
        {
            var item = _menuItem;
            _menuItem = null;
            if (item == null) return;

            try
            {
                var owner = item.Owner ?? item.GetCurrentParent();
                if (owner == null)
                {
                    item.Dispose();
                    return;
                }

                // Called from the Preferences dialog, so this is already the UI
                // thread - but the menu belongs to MusicBee's main form, and
                // touching another thread's controls is how a plugin takes the host
                // down with it.
                if (owner.InvokeRequired)
                    owner.Invoke(new Action(() => DetachMenuItem(owner, item)));
                else
                    DetachMenuItem(owner, item);
            }
            catch (Exception ex)
            {
                LogToFallback("Plugin Uninstall: could not remove the menu entry", ex);
            }
        }

        private static void DetachMenuItem(ToolStrip owner, ToolStripItem item)
        {
            owner.Items.Remove(item);
            item.Dispose();
        }

        /// <summary>
        ///     Removes the files that ship beside the plugin assembly. The helper and
        ///     the text files are not held by anything, so they go unconditionally.
        ///     The core is deleted only once it is actually unmapped - Windows will
        ///     not unlink a loaded image, and a failed unload must not turn into a
        ///     silent failed delete.
        /// </summary>
        private void RemoveInstalledFiles()
        {
            string directory;
            try
            {
                directory = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);
            }
            catch (Exception ex)
            {
                LogToFallback("Plugin Uninstall: could not locate the plugin directory", ex);
                return;
            }

            if (string.IsNullOrEmpty(directory)) return;

            foreach (var name in InstalledFiles)
                TryDelete(Path.Combine(directory, name));

            if (NativeBridge.UnloadNativeLibrary())
                TryDelete(Path.Combine(directory, "mbrc_core.dll"));
            else
                LogToFallback(
                    "Plugin Uninstall: the core is still loaded",
                    "mbrc_core.dll was left in place because it could not be unmapped");
        }

        /// <summary>Deletes a file if it is there. Never throws.</summary>
        private void TryDelete(string path)
        {
            try
            {
                if (File.Exists(path)) File.Delete(path);
            }
            catch (Exception ex)
            {
                LogToFallback("Plugin Uninstall: could not remove " + path, ex);
            }
        }

        /// <summary>
        ///     Called by MusicBee when the user clicks Save/Apply in the Preferences
        ///     screen. The embedded panel holds only a Configure button now; settings
        ///     are edited and persisted in the settings dialog, so there is nothing to
        ///     apply here.
        /// </summary>
        [SuppressMessage(
            "Performance",
            "CA1822:Mark members as static",
            Justification =
                "MusicBee calls this on the plugin instance through its plugin contract; making it static breaks the entry point.")]
        public void SaveSettings()
        {
        }

        /// <summary>
        ///     Receives event Notifications from MusicBee. It is only required if the about.ReceiveNotificationFlags =
        ///     PlayerEvents.
        /// </summary>
        /// <param name="sourceFileUrl"></param>
        /// <param name="type"></param>
        public void ReceiveNotification(string sourceFileUrl, NotificationType type)
        {
            if (_host == null)
                return;

            _host.LogNotification(type.ToString(), sourceFileUrl);

            if (type == NotificationType.PluginStartup)
            {
                OpenSetupIfDue();
                return;
            }

            // Map MusicBee's notification to the core's NotificationType (the
            // generated FFI enum). Only the events the core re-queries are
            // forwarded; anything else is ignored.
            FfiGen.NotificationType coreType;
            switch (type)
            {
                case NotificationType.TrackChanged:
                    coreType = FfiGen.NotificationType.TrackChanged;
                    break;
                case NotificationType.PlayStateChanged:
                    coreType = FfiGen.NotificationType.PlayStateChanged;
                    break;
                case NotificationType.VolumeLevelChanged:
                    coreType = FfiGen.NotificationType.VolumeLevelChanged;
                    break;
                case NotificationType.VolumeMuteChanged:
                    coreType = FfiGen.NotificationType.VolumeMuteChanged;
                    break;
                case NotificationType.NowPlayingLyricsReady:
                    coreType = FfiGen.NotificationType.NowPlayingLyricsReady;
                    break;
                case NotificationType.NowPlayingArtworkReady:
                    coreType = FfiGen.NotificationType.NowPlayingArtworkReady;
                    break;
                case NotificationType.PlayingTracksChanged:
                    coreType = FfiGen.NotificationType.NowPlayingListChanged;
                    break;
                // Library changes carry the file they name: the core files exactly
                // what MusicBee reports, and walks the library for nothing else.
                case NotificationType.FileAddedToLibrary:
                    coreType = FfiGen.NotificationType.FileAddedToLibrary;
                    break;
                // An edit to the playing track is written, and `-Changed` raised,
                // only once it stops; `-Changing` comes at once.
                case NotificationType.TagsChanging:
                case NotificationType.TagsChanged:
                    coreType = FfiGen.NotificationType.TagsChanged;
                    break;
                case NotificationType.RatingChanging:
                case NotificationType.RatingChanged:
                    coreType = FfiGen.NotificationType.RatingChanged;
                    break;
                // A rename moves the track to a new path: a removal and an add.
                case NotificationType.FileDeleted:
                case NotificationType.FileRemovedFromLibrary:
                case NotificationType.FileRenamed:
                    coreType = FfiGen.NotificationType.FileDeleted;
                    break;
                case NotificationType.LibrarySwitched:
                    coreType = FfiGen.NotificationType.LibrarySwitched;
                    break;
                case NotificationType.FileAddedToInbox:
                case NotificationType.FileRemovedFromInbox:
                    coreType = FfiGen.NotificationType.InboxChanged;
                    break;
                case NotificationType.StopAfterCurrentChanged:
                    coreType = FfiGen.NotificationType.StopAfterCurrentChanged;
                    break;
                case NotificationType.PlayerShuffleChanged:
                    coreType = FfiGen.NotificationType.ShuffleChanged;
                    break;
                case NotificationType.PlayerRepeatChanged:
                    coreType = FfiGen.NotificationType.RepeatChanged;
                    break;
                default:
                    return;
            }

            // The busiest MusicBee-facing entry point, and the bridge guards the
            // FFI call too: a notification must never throw back into MusicBee's
            // event dispatch.
            try
            {
                _host.HandleNotification((int)coreType, sourceFileUrl);
            }
            catch (Exception ex)
            {
                LogToFallback("ReceiveNotification failed", ex);
            }
        }
    }
}
