using System.Drawing;
using System.Windows.Forms;
using MusicBeePlugin.Ffi;
using static MusicBeePlugin.Settings.SettingsLayout;

namespace MusicBeePlugin.Settings
{
    internal sealed class FirewallPanel : TableLayoutPanel
    {
        private static readonly Color Amber = Color.FromArgb(153, 89, 0);
        private readonly Label _power = StatusLabel("Checking...");
        private readonly Label _network = StatusLabel(string.Empty);
        private readonly Label _tcp = StatusLabel(string.Empty);
        private readonly Label _listener = StatusLabel(string.Empty);
        private readonly Label _discovery = StatusLabel(string.Empty);
        private readonly Label _mdns = StatusLabel(string.Empty);
        private readonly Label _hint = StatusLabel(string.Empty);

        public FirewallPanel(SettingsRows rows, Button update, Button check)
        {
            DoubleBuffered = true;
            Font = SystemFonts.MessageBoxFont;
            ColumnCount = 2;
            Padding = new Padding(4, 0, 4, 0);
            ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, LabelColumnWidth));
            ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));

            rows.Add(this, "Windows Firewall", Pair(_power, _network), endsBlock: true);
            rows.Add(this, "Listener", Pair(_tcp, _listener));
            rows.Add(this, "Discovery", Pair(StatusLabel("UDP 45345"), _discovery));
            rows.Add(this, "mDNS", Pair(StatusLabel("UDP 5353"), _mdns), endsBlock: true);
            rows.Add(this, string.Empty, ActionRow(update, check));
            _hint.MinimumSize = new Size(0, Font.Height * 2 + 6);
            rows.Add(this, string.Empty, _hint, endsBlock: true);
        }

        public static Button ActionButton(string text) => new Button
        {
            Text = text,
            AutoSize = true,
            AutoSizeMode = AutoSizeMode.GrowAndShrink,
        };

        private static Label StatusLabel(string text) => new Label
        {
            Text = text,
            AutoSize = true,
            Anchor = AnchorStyles.Left,
            Padding = new Padding(0, 6, 0, 0),
        };

        private static FlowLayoutPanel Pair(Label first, Label second)
        {
            first.MinimumSize = new Size(88, 0);
            return ActionRow(first, second);
        }

        public void SetHint(string text, Color color)
        {
            _hint.Text = text;
            _hint.ForeColor = color;
        }

        public void Display(FirewallStatus status, int port)
        {
            SuspendLayout();
            try
            {
                var on = status?.firewall == FirewallStates.On;
                var off = status?.firewall == FirewallStates.Off;
                _power.Text = on ? "On" : off ? "Off" : "Unavailable";
                _power.ForeColor = on ? Color.Green : off ? Color.Firebrick : SystemColors.GrayText;
                var isPublic = status?.public_network == FirewallStates.On;
                _network.Text = isPublic ? "Public network active"
                    : status?.public_network == FirewallStates.Off ? "No Public network active" : "Profile unknown";
                _network.ForeColor = isPublic ? Amber : SystemColors.GrayText;
                _tcp.Text = $"TCP {port}";
                DisplayRule(_listener, status?.rule, isPublic);
                DisplayRule(_discovery, status?.discovery, isPublic);
                DisplayRule(_mdns, status?.mdns, isPublic);
                if (status == null)
                    SetHint("Could not read the firewall rules. Choose Check again to retry.", SystemColors.GrayText);
                else if (status.legacy_port > 0)
                    SetHint($"Choose Update rules to confirm whether the existing TCP {status.legacy_port} rule belongs to MusicBee Remote.", Amber);
                else if (isPublic && FirewallStates.Matches(status, status.mdns != FirewallStates.Off, false))
                    SetHint("These rules exclude Public networks. Leave them unchanged to keep Public access off.", Amber);
                else
                    SetHint("Rules use the saved port and mDNS settings. Public access applies to every Public network.", SystemColors.GrayText);
            }
            finally
            {
                ResumeLayout(true);
            }
        }

        private static void DisplayRule(Label label, string rule, bool isPublic)
        {
            label.Text = rule == null ? "Unavailable" : FirewallStates.DescribeRule(rule);
            switch (rule)
            {
                case FirewallStates.OpenPublic:
                case "legacy":
                    label.ForeColor = Amber;
                    break;
                case FirewallStates.TrustedOnly:
                case FirewallStates.RuleOpen:
                    label.ForeColor = isPublic ? Amber : Color.Green;
                    break;
                case null:
                case FirewallStates.Off:
                    label.ForeColor = SystemColors.GrayText;
                    break;
                default:
                    label.ForeColor = Color.Firebrick;
                    break;
            }
        }
    }
}
