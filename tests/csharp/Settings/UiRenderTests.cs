using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;
using AwesomeAssertions;
using MusicBeePlugin;
using MusicBeePlugin.Ffi;
using MusicBeePlugin.Host;
using MusicBeePlugin.Settings;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Settings
{
    /// <summary>
    ///     Renders every settings page and setup step to PNG, so the UI can be looked
    ///     at without MusicBee, and fails when a page outgrows its window.
    /// </summary>
    /// <remarks>
    ///     Explicit, so an ordinary run skips them; <c>tools/render-ui.ps1</c> runs
    ///     them. The host's core never starts, so live values read as unavailable.
    ///     <c>MBRC_RENDER_DIR</c> picks the folder and <c>MBRC_RENDER_SCALE</c> the
    ///     font scale, which drives the same autoscaling a high-DPI display does.
    /// </remarks>
    public class UiRenderTests
    {
        [Fact]
        public void PartyMode_DefaultsToGuestAndPreservesPendingRoleAcrossRefresh()
        {
            OnStaThread(host =>
            {
                using (var dialog = Shown(new PartyModeDialog(host)))
                {
                    dialog.ShowStatus(new PartyModeStatus());
                    Find<ComboBox>(dialog, c => c.Enabled).SelectedItem.Should().Be("Guest");
                    Find<Button>(dialog, b => b.Text == "Set role").Enabled.Should().BeFalse();
                    Find<Label>(dialog, l => l.Text.StartsWith("No devices", StringComparison.Ordinal)).Visible.Should().BeTrue();

                    var status = PartyState();
                    dialog.ShowStatus(status);
                    var devices = Find<ListView>(dialog, l => l.Visible);
                    Find<CheckBox>(dialog, c => c.Text == "Show refused requests (1)").Checked = true;
                    var history = Find<ListView>(dialog, l => l != devices);
                    var entry = history.Items[0];
                    devices.Items[0].Selected = true;
                    var role = Find<ComboBox>(dialog, c => c.Text == "DJ");
                    role.SelectedItem = "Listener";
                    status.devices[0].label = "Updated name";
                    dialog.ShowStatus(status);
                    role.SelectedItem.Should().Be("Listener");
                    var updated = PartyState();
                    updated.devices[0].role = "host";
                    dialog.ShowStatus(updated);
                    role.SelectedItem.Should().Be("Host");
                    history.Items[0].Should().BeSameAs(entry);
                    Find<TextBox>(dialog, t => true).Text = "unmatched";
                    role.Enabled.Should().BeFalse();
                    Find<Button>(dialog, b => b.Text == "Set role").Enabled.Should().BeFalse();
                    Find<Label>(dialog, l => l.Text.StartsWith("No matching", StringComparison.Ordinal)).Visible.Should().BeTrue();
                }
            });
        }

        [Fact]
        public void PartyMode_HidesExistingCodeUntilTheSelectedRoleMatches()
        {
            OnStaThread(host =>
            {
                using (var dialog = Shown(new PartyModeDialog(host)))
                {
                    var status = PartyState();
                    status.pairing_code_role = "host";
                    dialog.ShowStatus(status);
                    var copy = Find<Button>(dialog, b => b.Text == "Copy code");
                    var picker = Find<ComboBox>(dialog, c => c.Enabled);
                    var message = Find<Label>(dialog, l => l.Text.Contains("still grants Host"));
                    copy.Visible.Should().BeFalse();
                    message.Text.Should().NotContain(status.pairing_code);
                    picker.SelectedItem = "Host";
                    copy.Visible.Should().BeTrue();
                    message.Text.Should().Contain(status.pairing_code);
                    picker.SelectedItem = "Guest";
                    dialog.ShowStatus(status);
                    copy.Visible.Should().BeFalse();
                    message.Text.Should().NotContain(status.pairing_code);
                    dialog.ShowStatus(null);
                    picker.Enabled.Should().BeFalse();
                    Find<Button>(dialog, b => b.Text == "Generate code").Enabled.Should().BeFalse();
                }
            });
        }

        private sealed class PartyHost : IPartyModeHost
        {
            public PartyModeStatus Status { get; set; } = PartyState();
            public string RequestedRole { get; private set; }
            public int ClearAttempts { get; private set; }

            public PartyModeStatus ReadPartyModeStatus() => Status;

            public bool GeneratePairingCode(string role)
            {
                RequestedRole = role;
                return false;
            }

            public bool ClearPartyRefusals()
            {
                ClearAttempts++;
                return false;
            }

            public bool SetPartyMode(bool enabled) => throw new InvalidOperationException();
            public bool SetPartyRole(string key, string role) => throw new InvalidOperationException();
        }

        [Fact]
        public void PartyMode_FailedGenerationWarnsAndKeepsTheOriginalRole()
        {
            OnStaThread(_ =>
            {
                var host = new PartyHost();
                host.Status.pairing_code_role = "host";
                var warnings = new List<string>();
                using (var dialog = Shown(new PartyModeDialog(host, FailUnexpectedCopy, warnings.Add)))
                {
                    Find<Button>(dialog, b => b.Text == "Replace code").PerformClick();
                    host.RequestedRole.Should().Be("guest");
                    warnings.Should().Equal("Could not generate a pairing code.");
                    Find<Button>(dialog, b => b.Text == "Copy code").Visible.Should().BeFalse();
                    Find<Label>(dialog, l => l.Text.Contains("still grants Host")).Visible.Should().BeTrue();
                }
            });
        }

        [Fact]
        public void PartyMode_FailedClearWarnsAndRetainsRefusedRequests()
        {
            OnStaThread(_ =>
            {
                var host = new PartyHost();
                var warnings = new List<string>();
                using (var dialog = Shown(new PartyModeDialog(host, FailUnexpectedCopy, warnings.Add)))
                {
                    var activity = Find<CheckBox>(dialog, c => c.Text == "Show refused requests (1)");
                    activity.Checked = true;
                    Find<Button>(dialog, b => b.Text == "Clear history").PerformClick();
                    host.ClearAttempts.Should().Be(1);
                    warnings.Should().Equal("Could not clear refused requests.");
                    activity.Text.Should().Be("Hide refused requests (1)");
                    Find<ListView>(dialog, l => l.Columns[0].Text == "Time").Items.Count.Should().Be(1);
                }
            });
        }

        private static void FailUnexpectedCopy(string code) => throw new InvalidOperationException();

        [Theory]
        [InlineData(null, "guest")]
        [InlineData("654321", "guest")]
        [InlineData("123456", "host")]
        public void PartyMode_RechecksCodeAndRoleBeforeCopy(string currentCode, string currentRole)
        {
            OnStaThread(_ =>
            {
                var host = new PartyHost();
                var warnings = new List<string>();
                using (var dialog = Shown(new PartyModeDialog(host, FailUnexpectedCopy, warnings.Add)))
                {
                    var copy = Find<Button>(dialog, b => b.Text == "Copy code");
                    copy.Visible.Should().BeTrue();
                    host.Status = PartyState();
                    host.Status.pairing_code = currentCode;
                    host.Status.pairing_code_role = currentRole;
                    copy.PerformClick();
                    warnings.Should().BeEmpty();
                    copy.Text.Should().Be("Copy code");
                    copy.Visible.Should().Be(currentCode != null && currentRole == "guest");
                }
            });
        }

        [Fact]
        public void PartyMode_BusyClipboardWarnsAndAllowsRetry()
        {
            OnStaThread(_ =>
            {
                var host = new PartyHost();
                var warnings = new List<string>();
                var attempts = new List<string>();
                void Copy(string code)
                {
                    attempts.Add(code);
                    if (attempts.Count == 2)
                        throw new ExternalException();
                }

                using (var dialog = Shown(new PartyModeDialog(host, Copy, warnings.Add)))
                {
                    var copy = Find<Button>(dialog, b => b.Text == "Copy code");
                    copy.PerformClick();
                    copy.Text.Should().Be("Copied");
                    copy.PerformClick();
                    copy.Text.Should().Be("Copy code");
                    warnings.Should().Equal("The clipboard is busy. Try copying again.");
                    copy.PerformClick();
                    copy.Text.Should().Be("Copied");
                    attempts.Should().Equal("123456", "123456", "123456");
                }
            });
        }

        [Fact(Explicit = true)]
        public void PartyMode_RendersEmptyAndExpandedActivity()
        {
            OnStaThread(host =>
            {
                using (var dialog = Shown(new PartyModeDialog(host)))
                {
                    dialog.ShowStatus(new PartyModeStatus());
                    Save(dialog, "party-empty");
                    dialog.ShowStatus(PartyState());
                    var activity = Find<CheckBox>(dialog, c => c.Text == "Show refused requests (1)");
                    activity.Checked = true;
                    Settle();
                    Descendants(dialog).OfType<ListView>().Count(l => l.Visible).Should().Be(2);
                    Save(dialog, "party-activity");
                    dialog.Size = dialog.MinimumSize;
                    dialog.PerformLayout();
                    foreach (var list in Descendants(dialog).OfType<ListView>())
                        list.ClientSize.Height.Should().BeGreaterThan(list.Font.Height * 2);
                    Save(dialog, "party-minimum");
                    activity.Checked = false;
                    Descendants(dialog).OfType<ListView>().Count(l => l.Visible).Should().Be(1);
                }
            });
        }

        private static PartyModeStatus PartyState() => new PartyModeStatus
        {
            enabled = true,
            pairing_code = "123456",
            pairing_code_role = "guest",
            pairing_code_expires_in = 120,
            devices = new List<PartyDevice>
            {
                new PartyDevice { key = "a", label = "Kitchen", role = "dj", kind = "android", weaker_trust = true, address = "192.0.2.1" },
            },
            refusals = new List<PartyRefusal>
            {
                new PartyRefusal { client = "Kitchen", op = "player_play", capability = "playback" },
            },
        };

        [Fact(Explicit = true)]
        public void SettingsPages_RenderWithoutScrolling()
        {
            OnStaThread(host =>
            {
                using (var dialog = Shown(new SettingsDialog(host, "2.0.0")))
                {
                    foreach (var page in SettingsPages.All.Select(p => p.Page))
                    {
                        dialog.ShowPage(page);
                        Settle();
                        Save(dialog, "settings-" + Slug(page.ToString()));
                        AssertNoPageScrolls(dialog);
                    }

                    dialog.ShowPage(SettingsPage.Firewall);
                    WaitForFirewallCheck(dialog);
                    var remove = Find<Button>(dialog, b => b.Text == "Remove firewall rules");
                    remove.Visible.Should().BeTrue();
                    remove.Enabled.Should().BeFalse();
                    var consent = Find<CheckBox>(dialog, b => b.Text.Contains("Public networks"));
                    consent.Checked.Should().BeFalse();
                    consent.Enabled.Should().BeTrue();
                    dialog.ShowFirewall(new FirewallStatus
                    {
                        rule = "legacy",
                        legacy_port = 3000,
                        discovery = "missing",
                        mdns = "missing",
                        firewall = "on",
                        public_network = "on",
                    }, 3000);
                    Settle();
                    Find<Label>(dialog, l => l.Text.Contains("Public network active")).Visible.Should().BeTrue();
                    Find<Button>(dialog, b => b.Text == "Update rules").Enabled.Should().BeTrue();
                    Save(dialog, "settings-firewall-legacy");
                    AssertNoPageScrolls(dialog);
                    dialog.ShowFirewall(new FirewallStatus
                    {
                        rule = "trusted_only",
                        discovery = "trusted_only",
                        mdns = "off",
                        managed = true,
                        firewall = "on",
                        public_network = "on",
                    }, 3101);
                    Settle();
                    remove.Enabled.Should().BeTrue();
                    Find<Label>(dialog, l => l.Text == "TCP 3101").Visible.Should().BeTrue();
                    Find<CheckBox>(dialog, b => b.Text.StartsWith("Update TCP", StringComparison.Ordinal)).Checked = true;
                    consent.Enabled.Should().BeTrue();
                    consent.Checked.Should().BeFalse();
                    AssertRestrictedRules(dialog);
                    Save(dialog, "settings-firewall-managed");
                    AssertNoPageScrolls(dialog);

                    dialog.ShowPage(SettingsPage.Access);
                    var filter = Find<ComboBox>(dialog, c => c.Items.Contains("Specific addresses"));
                    foreach (var mode in new[] { "Address range", "Specific addresses" })
                    {
                        filter.SelectedItem = mode;
                        Settle();
                        Save(dialog, "settings-access-" + Slug(mode));
                        AssertNoPageScrolls(dialog);
                    }
                }
            });
        }

        [Fact(Explicit = true)]
        public void SetupSteps_RenderWithoutScrolling()
        {
            OnStaThread(host =>
            {
                var status = new SetupStatus { needed = true, upgrade = true };
                using (var wizard = Shown(new SetupWizard(host, status)))
                {
                    for (var step = 0; step < wizard.StepCount; step++)
                    {
                        wizard.ShowStep(step);
                        Settle();
                        WaitForFirewallCheck(wizard);
                        Save(wizard, "setup-" + step.ToString(CultureInfo.InvariantCulture));
                        AssertNoPageScrolls(wizard);
                    }

                    wizard.ShowStep(1);
                    Settle();
                    wizard.ShowFirewall(new FirewallStatus
                    {
                        rule = "trusted_only",
                        discovery = "disabled",
                        mdns = "other_profile",
                        firewall = "off",
                        public_network = "on",
                    });
                    Settle();
                    Save(wizard, "setup-1-public-network");
                    var next = Find<Button>(wizard, b => b.Text == "Next");
                    next.Enabled.Should().BeFalse("a Public network has to be confirmed first");
                    AssertNoPageScrolls(wizard);
                    var update = Find<Button>(wizard, b => b.Text == "Update rules");
                    update.Visible.Should().BeTrue();
                    Find<Label>(wizard, l => l.Text == "UDP 45345").Visible.Should().BeTrue();
                    Find<Label>(wizard, l => l.Text == "Disabled").ForeColor.Should().Be(Color.Firebrick);
                    Find<CheckBox>(wizard, c => c.Text.Contains("I understand")).Checked = true;
                    next.Enabled.Should().BeTrue();
                    wizard.ShowFirewall(new FirewallStatus
                    {
                        rule = "trusted_only",
                        discovery = "trusted_only",
                        mdns = "trusted_only",
                        firewall = "on",
                        public_network = "on",
                    });
                    Settle();
                    update.Text.Should().Be("Change profiles");
                    update.Visible.Should().BeTrue();
                    AssertRestrictedRules(wizard);
                    Save(wizard, "setup-firewall-restricted");
                    AssertNoPageScrolls(wizard);
                }
            });
        }

        [Fact(Explicit = true)]
        public void ConnectQrDialog_RendersEachState()
        {
            OnStaThread(host =>
            {
                var cases = new[]
                {
                    ("connect-qr", new ConnectQr
                    {
                        link = "https://mbrc.kelsos.net/connect#v=1&h=192.168.1.5,172.20.48.1&p=3000",
                        png = FakeQrPng(WorstCaseQrPixels),
                        addresses = new List<string> { "192.168.1.5", "172.20.48.1" },
                        port = 3000,
                    }),
                    ("connect-qr-no-address", new ConnectQr { link = string.Empty, png = new List<byte>(), addresses = new List<string>(), port = 3000 }),
                    ("connect-qr-no-core", null),
                };
                foreach (var (name, qr) in cases)
                {
                    using (var dialog = Shown(new ConnectQrDialog(qr)))
                    {
                        Save(dialog, name);
                        var note = qr == null || qr.png.Count == 0 ? null : ConnectQrDialog.AppVersionNote;
                        if (note != null)
                            Find<Label>(dialog, l => l.Text == note).Visible.Should().BeTrue();
                        dialog.Height.Should().BeLessThan(Screen.PrimaryScreen.WorkingArea.Height);
                    }
                }
            });
        }

        /// <summary>The side of a version 12 code at 6 px a module with its quiet zone, the largest the core draws.</summary>
        private const int WorstCaseQrPixels = (65 + 8) * 6;

        /// <summary>A checkerboard PNG standing in for the core's code, which needs the native core to draw.</summary>
        private static List<byte> FakeQrPng(int side)
        {
            using (var bitmap = new Bitmap(side, side))
            using (var stream = new MemoryStream())
            {
                for (var y = 0; y < side; y++)
                    for (var x = 0; x < side; x++)
                        bitmap.SetPixel(x, y, (x / 6 + y / 6) % 2 == 0 ? Color.Black : Color.White);
                bitmap.Save(stream, ImageFormat.Png);
                return stream.ToArray().ToList();
            }
        }

        private static string OutputDir
        {
            get
            {
                var dir = Environment.GetEnvironmentVariable("MBRC_RENDER_DIR");
                if (string.IsNullOrEmpty(dir))
                    dir = Path.Combine(AppContext.BaseDirectory, "ui-renders");
                Directory.CreateDirectory(dir);
                return dir;
            }
        }

        private static float Scale =>
            float.TryParse(Environment.GetEnvironmentVariable("MBRC_RENDER_SCALE"), NumberStyles.Float,
                CultureInfo.InvariantCulture, out var scale) && scale > 0
                ? scale
                : 1f;

        /// <summary>WinForms needs an STA thread; the test runner's are MTA.</summary>
        private static void OnStaThread(Action<PluginHost> render)
        {
            Exception failure = null;
            var thread = new Thread(() =>
            {
                try
                {
                    // MusicBee draws with visual styles; without them controls render in the flat classic look.
                    Application.EnableVisualStyles();
                    var storage = Path.Combine(Path.GetTempPath(), "mbrc-render-storage");
                    Directory.CreateDirectory(storage);
                    using (var host = new PluginHost(new Plugin.MusicBeeApiInterface(), storage, "2.0.0"))
                    {
                        render(host);
                    }
                }
                catch (Exception ex)
                {
                    failure = ex;
                }
            });
            thread.SetApartmentState(ApartmentState.STA);
            thread.Start();
            thread.Join();
            if (failure != null)
                throw new InvalidOperationException("Rendering failed", failure);
        }

        /// <summary>Show <paramref name="form" /> off-screen at the requested scale.</summary>
        private static T Shown<T>(T form) where T : Form
        {
            if (Math.Abs(Scale - 1f) > 0.01f)
                form.Font = new Font(form.Font.FontFamily, form.Font.Size * Scale);
            form.StartPosition = FormStartPosition.Manual;
            form.Location = new Point(-10000, 0);
            form.Show();
            Settle();
            return form;
        }

        /// <summary>
        ///     Wait out the firewall step's background check, so its reply cannot land
        ///     after a status the test sets by hand.
        /// </summary>
        private static void WaitForFirewallCheck(Form wizard)
        {
            var recheck = Find<Button>(wizard, b => b.Text == "Check again");
            for (var i = 0; i < 300 && !recheck.Enabled; i++)
                Settle();
        }

        /// <summary>Let layout and background replies land: the firewall check answers through BeginInvoke.</summary>
        private static void Settle()
        {
            for (var i = 0; i < 20; i++)
            {
                Application.DoEvents();
                Thread.Sleep(25);
            }
        }

        private static void Save(Form form, string name)
        {
            using (var bitmap = new Bitmap(form.Width, form.Height))
            {
                form.DrawToBitmap(bitmap, new Rectangle(0, 0, form.Width, form.Height));
                var suffix = Math.Abs(Scale - 1f) > 0.01f
                    ? "-x" + Scale.ToString("0.##", CultureInfo.InvariantCulture)
                    : string.Empty;
                bitmap.Save(Path.Combine(OutputDir, name + suffix + ".png"), ImageFormat.Png);
            }
        }

        /// <summary>The visible page must fit: a scrollbar means it outgrew the window.</summary>
        private static void AssertNoPageScrolls(Form form)
        {
            var page = Descendants(form).OfType<ScrollableControl>()
                .FirstOrDefault(c => c.AutoScroll && c.Visible);
            if (page == null)
                return;
            var heading = page.Controls.OfType<Label>().FirstOrDefault()?.Text ?? form.Text;
            var details = $"{heading} at scale {Scale} needs {page.DisplayRectangle.Size} within {page.ClientSize}";
            page.VerticalScroll.Visible.Should().BeFalse("the page should fit vertically. {0}", details);
            page.HorizontalScroll.Visible.Should().BeFalse("the page should fit horizontally. {0}", details);
        }

        private static void AssertRestrictedRules(Form form)
        {
            var panel = Find<FirewallPanel>(form, p => p.Visible);
            Find<Label>(panel, l => l.Text == "On").ForeColor.Should().Be(Color.Green);
            var warning = Find<Label>(panel, l => l.Text == "Public network active");
            warning.ForeColor.Should().NotBe(Color.Green);
            Find<Label>(panel, l => l.Text == "Private and Domain only").ForeColor.Should().Be(warning.ForeColor);
            var lastPort = Find<Label>(panel, l => l.Text == "UDP 5353");
            var actions = Find<Button>(panel, b => b.Text == "Check again");
            actions.PointToScreen(Point.Empty).Y.Should().BeGreaterThan(lastPort.PointToScreen(new Point(0, lastPort.Height)).Y);
        }

        private static T Find<T>(Control root, Func<T, bool> match) where T : Control =>
            Descendants(root).OfType<T>().First(match);

        private static IEnumerable<Control> Descendants(Control root)
        {
            foreach (Control child in root.Controls)
            {
                yield return child;
                foreach (var grandchild in Descendants(child))
                    yield return grandchild;
            }
        }

        private static string Slug(string text) =>
            new string(text.Select(c => char.IsLetterOrDigit(c) ? char.ToLowerInvariant(c) : '-').ToArray()).Trim('-');
    }
}
