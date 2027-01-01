using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows.Forms;
using MusicBeePlugin.Ffi;

namespace MusicBeePlugin.Settings
{
    internal interface IPartyModeHost
    {
        PartyModeStatus ReadPartyModeStatus();
        bool GeneratePairingCode(string role);
        bool ClearPartyRefusals();
        bool SetPartyMode(bool enabled);
        bool SetPartyRole(string key, string role);
    }

    /// <summary>
    ///     The Party Mode window: the switch, the devices and their roles, pairing
    ///     with a chosen role, and what was refused.
    /// </summary>
    /// <remarks>
    ///     Its own window rather than a group in Settings because it is used during
    ///     the party, and everything in it applies at once, where Settings applies
    ///     on Save. The core owns all of it; this renders the core's state and
    ///     re-reads it on a timer, faster while a pairing code counts down.
    /// </remarks>
    internal sealed class PartyModeDialog : Form
    {
        // Display label + the role name the core round-trips, in order of trust.
        internal static readonly (string Label, string Value)[] Roles =
        {
            ("Host", "host"),
            ("DJ", "dj"),
            ("Guest", "guest"),
            ("Listener", "listener"),
        };

        private const int IdleRefreshMs = 3000;
        private const int CountdownRefreshMs = 1000;

        private readonly IPartyModeHost _host;
        private readonly Action<string> _writeClipboard;
        private readonly Action<string> _warn;
        private readonly Timer _timer;
        private CheckBox _enabled;
        private ListView _devices;
        private TextBox _search;

        /// <summary>The devices the core last reported, before the search narrows them.</summary>
        private List<PartyDevice> _allDevices = new List<PartyDevice>();

        /// <summary>What the list shows, so a refresh that changes nothing leaves it alone.</summary>
        private string _shown;
        private Label _trustNote;
        private ComboBox _role;
        private Button _setRole;
        private ComboBox _codeRole;
        private Label _codeStatus;
        private Button _copyCode;
        private ListView _refusals;
        private Label _emptyDevices;
        private Label _selectionHint;
        private bool _refreshingDevices;
        private CheckBox _activity;
        private Button _clear;
        private Button _generate;

        /// <summary>The code on offer, or null when none is outstanding.</summary>
        private string _code;
        private PartyModeStatus _status;

        /// <summary>True while the controls are filled from the core.</summary>
        private bool _loading;

        public PartyModeDialog(IPartyModeHost host) : this(host, Clipboard.SetText, null)
        {
        }

        internal PartyModeDialog(IPartyModeHost host, Action<string> writeClipboard, Action<string> warn)
        {
            _host = host;
            _writeClipboard = writeClipboard;
            _warn = warn ?? ShowWarning;

            Text = "MusicBee Remote - Party Mode";
            FormBorderStyle = FormBorderStyle.Sizable;
            StartPosition = FormStartPosition.CenterScreen;
            MinimizeBox = false;
            ShowInTaskbar = false;
            ShowIcon = false;
            AutoScaleMode = AutoScaleMode.Font;
            ClientSize = new Size(680, 610);

            BuildLayout();

            _timer = new Timer { Interval = IdleRefreshMs };
            _timer.Tick += (s, e) => Reload();
            _timer.Start();
        }

        protected override void OnLoad(EventArgs e)
        {
            MinimumSize = SizeFromClientSize(new Size(ClientSize.Width * 9 / 10, ClientSize.Height * 9 / 10));
            base.OnLoad(e);
            Reload();
        }

        protected override void OnFormClosed(FormClosedEventArgs e)
        {
            _timer.Stop();
            _timer.Dispose();
            base.OnFormClosed(e);
        }

        private void BuildLayout()
        {
            var root = new TableLayoutPanel
            {
                Dock = DockStyle.Fill,
                ColumnCount = 1,
                Padding = new Padding(12),
            };
            root.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            root.RowStyles.Add(new RowStyle(SizeType.Percent, 65));
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            var activityHeight = new RowStyle(SizeType.Percent, 0);
            root.RowStyles.Add(activityHeight);
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));

            _enabled = new CheckBox
            {
                Text = "Enable Party Mode",
                AutoSize = true,
                Margin = new Padding(3, 0, 3, 4),
            };
            _enabled.CheckedChanged += (s, e) => Switch();

            var header = new TableLayoutPanel { ColumnCount = 1, AutoSize = true, Margin = new Padding(0, 0, 0, 12) };
            header.Controls.Add(_enabled);
            header.Controls.Add(Caption("Guests can browse and queue one song at a time. When off, everyone has full control."));
            root.Controls.Add(header);
            root.Controls.Add(BuildDevicesGroup());
            root.Controls.Add(BuildPairingGroup());

            var activity = BuildRefusalsGroup();
            activity.Visible = false;
            root.Controls.Add(activity);
            _activity = new CheckBox { Appearance = Appearance.Button, AutoSize = true, Anchor = AnchorStyles.Left };
            _activity.CheckedChanged += (s, e) =>
            {
                activityHeight.Height = _activity.Checked ? 35 : 0;
                activity.Visible = _activity.Checked;
                UpdateActivityLabel();
            };
            var footer = new TableLayoutPanel { ColumnCount = 2, Dock = DockStyle.Fill, AutoSize = true, Margin = Padding.Empty };
            footer.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            footer.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            footer.Controls.Add(_activity);
            footer.Controls.Add(BuildCloseRow());
            root.Controls.Add(footer);
            Controls.Add(root);
        }

        private void UpdateActivityLabel()
        {
            _activity.Text = (_activity.Checked ? "Hide" : "Show") + " refused requests (" + _refusals.Items.Count + ")";
        }

        private static void StretchColumn(ListView list, int index)
        {
            var widths = list.Columns.Cast<ColumnHeader>().Select(c => c.Width).ToArray();
            var initialHeight = list.Font.Height;
            list.FontChanged += (s, e) =>
            {
                for (var i = 0; i < widths.Length; i++)
                    if (i != index)
                        list.Columns[i].Width = widths[i] * list.Font.Height / initialHeight;
            };
            list.ClientSizeChanged += (s, e) =>
            {
                var otherWidths = list.Columns.Cast<ColumnHeader>().Where(c => c.Index != index).Sum(c => c.Width);
                list.Columns[index].Width = Math.Max(90, list.ClientSize.Width - otherWidths - 2);
            };
        }

        private GroupBox BuildDevicesGroup()
        {
            _devices = new ListView
            {
                View = View.Details,
                FullRowSelect = true,
                MultiSelect = false,
                HideSelection = false,
                HeaderStyle = ColumnHeaderStyle.Nonclickable,
                ShowItemToolTips = true,
                Dock = DockStyle.Fill,
            };
            _devices.Columns.Add("Device", 150);
            _devices.Columns.Add("Kind", 65);
            _devices.Columns.Add("Role", 65);
            _devices.Columns.Add("Address", 110);
            _devices.Columns.Add("Last seen", 95);
            StretchColumn(_devices, 0);
            _devices.SelectedIndexChanged += (s, e) => FollowSelection();

            _search = new TextBox { Width = 240 };
            _search.TextChanged += (s, e) => ShowDevices();
            var refresh = new Button { Text = "Refresh", AutoSize = true };
            refresh.Click += (s, e) => Reload();
            var searchRow = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, ColumnCount = 3 };
            searchRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            searchRow.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            searchRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            var searchLabel = Caption("Search devices");
            searchLabel.Anchor = AnchorStyles.Left;
            _search.Anchor = AnchorStyles.Left | AnchorStyles.Right;
            searchRow.Controls.Add(searchLabel);
            searchRow.Controls.Add(_search);
            searchRow.Controls.Add(refresh);
            searchRow.Margin = new Padding(0, 0, 0, 6);

            _trustNote = new Label
            {
                Text = "Android device IDs are unverified. Anyone who reads an ID on the network can claim that role.",
                AutoSize = true,
                MaximumSize = new Size(500, 0),
                ForeColor = SystemColors.ControlText,
                Visible = false,
                Margin = new Padding(0, 4, 0, 0),
            };

            _role = RoleCombo();
            _setRole = new Button { Text = "Set role", AutoSize = true, Enabled = false };
            _setRole.Click += (s, e) => SetSelectedRole();
            _selectionHint = Caption("Select a device to change its role.");
            var roleRow = Flow(Caption("Role"), _role, _setRole, _selectionHint);
            _emptyDevices = new Label
            {
                Dock = DockStyle.Fill,
                TextAlign = ContentAlignment.MiddleCenter,
                BackColor = SystemColors.Window,
                ForeColor = SystemColors.WindowText,
                BorderStyle = BorderStyle.FixedSingle,
            };
            var results = new Panel { Dock = DockStyle.Fill };
            results.Controls.Add(_devices);
            results.Controls.Add(_emptyDevices);

            var layout = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1 };
            layout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.Controls.Add(searchRow);
            layout.Controls.Add(results);
            layout.Controls.Add(_trustNote);
            layout.Controls.Add(roleRow);
            return Group("Devices", layout);
        }

        private TableLayoutPanel BuildPairingGroup()
        {
            _codeRole = RoleCombo();
            _codeRole.SelectedIndex = Array.FindIndex(Roles, r => r.Value == "guest");
            var roleDescription = Caption(DescribeRole(Roles[_codeRole.SelectedIndex].Value));
            _generate = new Button { Text = "Generate code", AutoSize = true };
            _generate.Click += (s, e) =>
            {
                var generated = _host.GeneratePairingCode(Roles[_codeRole.SelectedIndex].Value);
                Reload();
                if (!generated)
                    _warn("Could not generate a pairing code.");
            };
            _copyCode = new Button { Text = "Copy code", AutoSize = true, Visible = false };
            _copyCode.Click += (s, e) => CopyCode();

            _codeStatus = new Label
            {
                AutoSize = true,
                MaximumSize = new Size(500, 0),
                ForeColor = SystemColors.ControlText,
                Margin = new Padding(0, 6, 0, 0),
            };

            var layout = new TableLayoutPanel { Dock = DockStyle.Top, ColumnCount = 1, AutoSize = true };
            _codeRole.SelectedIndexChanged += (s, e) =>
            {
                roleDescription.Text = DescribeRole(Roles[_codeRole.SelectedIndex].Value);
                ShowCode(_status);
            };
            layout.Controls.Add(Flow(Caption("Pair a device as"), _codeRole, _generate, _copyCode));
            layout.Controls.Add(roleDescription);
            layout.Controls.Add(_codeStatus);
            layout.Margin = new Padding(0, 0, 0, 12);
            return layout;
        }

        private static string DescribeRole(string role)
        {
            switch (role)
            {
                case "host": return "Full access, including library edits and playback controls.";
                case "dj": return "Can control playback, volume and the queue.";
                case "guest": return "Can browse and add one song at a time in Party Mode.";
                case "listener": return "Can browse only in Party Mode.";
                default: throw new ArgumentOutOfRangeException(nameof(role));
            }
        }

        private GroupBox BuildRefusalsGroup()
        {
            _refusals = new ListView
            {
                View = View.Details,
                FullRowSelect = true,
                HeaderStyle = ColumnHeaderStyle.Nonclickable,
                ShowItemToolTips = true,
                Dock = DockStyle.Fill,
            };
            _refusals.Columns.Add("Time", 70);
            _refusals.Columns.Add("Client", 150);
            _refusals.Columns.Add("Request", 150);
            _refusals.Columns.Add("Needs", 100);
            StretchColumn(_refusals, 2);
            _clear = new Button { Text = "Clear history", AutoSize = true, Anchor = AnchorStyles.Right };
            _clear.Click += (s, e) =>
            {
                var cleared = _host.ClearPartyRefusals();
                Reload();
                if (!cleared)
                    _warn("Could not clear refused requests.");
            };

            var layout = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1 };
            layout.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
            layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            layout.Controls.Add(_refusals);
            layout.Controls.Add(_clear);
            return Group("Refused requests", layout);
        }

        private Button BuildCloseRow()
        {
            var close = new Button { Text = "Close", AutoSize = true, Anchor = AnchorStyles.Right };
            close.Click += (s, e) => Close();
            CancelButton = close;
            return close;
        }

        private static GroupBox Group(string title, Control content)
        {
            var box = new GroupBox
            {
                Text = title,
                Dock = DockStyle.Fill,
                Padding = new Padding(8, 4, 8, 8),
                Margin = new Padding(0, 0, 0, 10),
            };
            box.Controls.Add(content);
            return box;
        }

        /// <summary>
        ///     A row of controls centred on its tallest one: a control anchored Left
        ///     only is centred vertically in a flow row, which a top padding would undo.
        /// </summary>
        private static FlowLayoutPanel Flow(params Control[] controls)
        {
            var row = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0, 6, 0, 0), WrapContents = false };
            foreach (var control in controls)
                control.Anchor = AnchorStyles.Left;
            row.Controls.AddRange(controls);
            return row;
        }

        private static Label Caption(string text) => new Label { Text = text, AutoSize = true };

        private static ComboBox RoleCombo()
        {
            var combo = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 110 };
            combo.Items.AddRange(Roles.Select(x => (object)x.Label).ToArray());
            return combo;
        }

        private void ShowWarning(string message)
        {
            MessageBox.Show(this, message, Text, MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }

        private void Switch()
        {
            if (_loading) return;
            if (!_host.SetPartyMode(_enabled.Checked))
                _warn("Party Mode could not be saved, so it may revert when MusicBee restarts.");
            Reload();
        }

        /// <summary>Render the core's Party Mode state, keeping the device selection.</summary>
        private void Reload()
        {
            ShowStatus(_host.ReadPartyModeStatus());
        }

        internal void ShowStatus(PartyModeStatus status)
        {
            _status = status;
            _codeRole.Enabled = status != null;
            _generate.Enabled = status != null;
            _loading = true;
            try
            {
                _enabled.Enabled = status != null;
                _enabled.Checked = status != null && status.enabled;
                _allDevices = status?.devices ?? new List<PartyDevice>();
                ShowDevices();
                ShowCode(status);
                ShowRefusals(status?.refusals);
            }
            finally
            {
                _loading = false;
            }

            _timer.Interval = string.IsNullOrEmpty(_code) ? IdleRefreshMs : CountdownRefreshMs;
        }

        /// <summary>
        ///     Fills the list with the devices the search matches, keeping the
        ///     selection and the scroll position.
        /// </summary>
        /// <remarks>
        ///     Skipped when the rows would come out the same: the list refreshes on a
        ///     timer, and rebuilding it each time threw away the place being read.
        /// </remarks>
        private void ShowDevices()
        {
            var rows = _allDevices
                .Where(Matches)
                .Select(device => new
                {
                    Device = device,
                    Cells = new[]
                    {
                        device.label ?? string.Empty,
                        KindLabel(device.kind),
                        RoleLabel(device.role),
                        device.address ?? string.Empty,
                        device.last_seen > 0 ? PanelText.Ago(device.last_seen) : "not yet",
                    },
                })
                .ToList();
            var shown = string.Join("\n", rows.Select(r => r.Device.key + "\t" + string.Join("\t", r.Cells)));
            _trustNote.Visible = _allDevices.Any(d => d.weaker_trust);
            _devices.Visible = rows.Count != 0;
            _emptyDevices.Visible = rows.Count == 0;
            _emptyDevices.Text = !_enabled.Enabled
                ? "The remote server is unavailable."
                : _allDevices.Count == 0
                    ? "No devices yet. Connect a remote or generate a pairing code below."
                    : "No matching devices. Try a different name, address or role.";
            if (shown == _shown) return;
            _shown = shown;

            var previous = SelectedDevice();
            var pendingRole = _role.SelectedIndex;
            var top = (_devices.TopItem?.Tag as PartyDevice)?.key;

            _refreshingDevices = true;
            _devices.BeginUpdate();
            try
            {
                _devices.Items.Clear();
                foreach (var row in rows)
                {
                    var item = new ListViewItem(row.Cells) { Tag = row.Device };
                    item.ToolTipText = row.Device.weaker_trust
                        ? row.Device.label + " - known by an unverified id (weaker trust)"
                        : row.Device.label;
                    if (previous != null && row.Device.key == previous.key) item.Selected = true;
                    _devices.Items.Add(item);
                }
            }
            finally
            {
                _devices.EndUpdate();
                _refreshingDevices = false;
            }

            var keep = _devices.Items.Cast<ListViewItem>().FirstOrDefault(i => ((PartyDevice)i.Tag).key == top);
            if (keep != null) _devices.TopItem = keep;
            FollowSelection();
            var current = SelectedDevice();
            if (previous != null && current != null && current.key == previous.key && current.role == previous.role)
                _role.SelectedIndex = pendingRole;
        }

        /// <summary>Whether a device matches the search, by name, kind, role or address.</summary>
        private bool Matches(PartyDevice device)
        {
            var term = _search.Text.Trim();
            if (term.Length == 0) return true;
            return new[] { device.label, KindLabel(device.kind), RoleLabel(device.role), device.address }
                .Any(text => (text ?? string.Empty).IndexOf(term, StringComparison.OrdinalIgnoreCase) >= 0);
        }

        /// <summary>The role picker follows the chosen device, so Set role starts from its current role.</summary>
        private void FollowSelection()
        {
            if (_refreshingDevices) return;
            var device = SelectedDevice();
            _selectionHint.Visible = device == null;
            _role.Enabled = device != null;
            _setRole.Enabled = device != null;
            _role.SelectedIndex = device == null ? -1 : Array.FindIndex(Roles, r => r.Value == device.role);
        }

        private void SetSelectedRole()
        {
            var device = SelectedDevice();
            if (device == null || _role.SelectedIndex < 0) return;
            if (!_host.SetPartyRole(device.key, Roles[_role.SelectedIndex].Value))
                _warn("That role could not be set.");
            Reload();
        }

        private PartyDevice SelectedDevice()
        {
            return _devices.SelectedItems.Count > 0 ? (PartyDevice)_devices.SelectedItems[0].Tag : null;
        }

        private void ShowCode(PartyModeStatus status)
        {
            var code = status?.pairing_code;
            if (code != _code)
            {
                _code = string.IsNullOrEmpty(code) ? null : code;
                _copyCode.Text = "Copy code";
            }

            var roleMatches = _code != null && status.pairing_code_role == Roles[_codeRole.SelectedIndex].Value;
            _copyCode.Visible = roleMatches;
            if (!roleMatches) _copyCode.Text = "Copy code";
            _codeStatus.Visible = status == null || _code != null || status.pairing_code_voided;
            _generate.Text = _code == null ? "Generate code" : "Replace code";
            if (status == null)
                _codeStatus.Text = "Not running";
            else if (_code != null && !roleMatches)
                _codeStatus.Text = "The active code still grants " + RoleLabel(status.pairing_code_role) + ". Replace it to change the role.";
            else if (_code != null)
                _codeStatus.Text = string.Format(
                    CultureInfo.CurrentCulture,
                    "Enter {0} on the device - grants {1} - {2} left",
                    _code,
                    RoleLabel(status.pairing_code_role),
                    PanelText.Countdown(status.pairing_code_expires_in));
            else
                _codeStatus.Text = status.pairing_code_voided
                    ? "That code was voided after too many wrong attempts - show another."
                    : "";
        }

        private void CopyCode()
        {
            var displayed = _code;
            Reload();
            if (displayed == null || displayed != _code || !_copyCode.Visible) return;
            try
            {
                _writeClipboard(displayed);
                _copyCode.Text = "Copied";
            }
            catch (ExternalException)
            {
                _copyCode.Text = "Copy code";
                _warn("The clipboard is busy. Try copying again.");
            }
        }

        private void ShowRefusals(List<PartyRefusal> refusals)
        {
            var entries = refusals ?? new List<PartyRefusal>();
            _clear.Enabled = entries.Count > 0;
            if (_refusals.Items.Count != entries.Count || _refusals.Items.Cast<ListViewItem>()
                .Select(item => (PartyRefusal)item.Tag).Zip(entries, SameRefusal).Any(same => !same))
                ReplaceRefusals(entries);
            UpdateActivityLabel();
        }

        private void ReplaceRefusals(List<PartyRefusal> entries)
        {
            _refusals.BeginUpdate();
            try
            {
                _refusals.Items.Clear();
                foreach (var refusal in entries)
                {
                    var when = DateTimeOffset.FromUnixTimeMilliseconds(refusal.unix_ms).ToLocalTime();
                    var row = new ListViewItem(when.ToString("HH:mm:ss", CultureInfo.CurrentCulture));
                    row.SubItems.Add(refusal.client ?? string.Empty);
                    row.SubItems.Add(refusal.op ?? string.Empty);
                    row.SubItems.Add(string.IsNullOrEmpty(refusal.capability) ? "-" : refusal.capability);
                    row.Tag = refusal;
                    row.ToolTipText = refusal.message;
                    _refusals.Items.Add(row);
                }
            }
            finally
            {
                _refusals.EndUpdate();
            }
        }

        private static bool SameRefusal(PartyRefusal a, PartyRefusal b) =>
            a.unix_ms == b.unix_ms && a.client == b.client && a.op == b.op &&
            a.capability == b.capability && a.message == b.message;

        internal static string RoleLabel(string role)
        {
            var index = Array.FindIndex(Roles, r => r.Value == role);
            return index >= 0 ? Roles[index].Label : role ?? string.Empty;
        }

        private static string KindLabel(string kind)
        {
            switch (kind)
            {
                case "paired": return "Paired";
                case "android": return "Android";
                default: return kind ?? string.Empty;
            }
        }
    }
}
