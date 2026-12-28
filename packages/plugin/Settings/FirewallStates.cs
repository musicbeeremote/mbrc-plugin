using System;
using System.Windows.Forms;
using MusicBeePlugin.Ffi;

namespace MusicBeePlugin.Settings
{
    /// <summary>
    ///     The values <see cref="Ffi.FirewallStatus" /> and <see cref="Ffi.FirewallFixResult" />
    ///     carry, mirroring <c>mbrc-helper</c>'s <c>RuleStatus</c> and the core's
    ///     <c>firewall::fix</c>. Strings rather than a generated enum, as with
    ///     <see cref="UpdateStates" />: a value this side does not know reads as
    ///     blocked or failed rather than failing to deserialize.
    /// </summary>
    internal static class FirewallStates
    {
        public const string RuleMissing = "missing";
        public const string RuleDisabled = "disabled";

        /// <summary>The rule blocks, or applies to outgoing traffic.</summary>
        public const string RuleBlocking = "blocking";

        public const string RuleOtherPort = "other_port";

        /// <summary>The rule opens the port, but not on the network profile active now.</summary>
        public const string RuleOtherProfile = "other_profile";

        public const string RuleOpen = "open";

        /// <summary>For <c>firewall</c> and <c>public_network</c>: <c>on</c>, <c>off</c> or <c>unknown</c>.</summary>
        public const string On = "on";

        public const string Off = "off";

        public const string FixDone = "done";

        /// <summary>The user declined the permission prompt.</summary>
        public const string FixDeclined = "declined";

        /// <summary>The helper ran without administrator rights.</summary>
        public const string FixNotElevated = "not_elevated";

        /// <summary>The helper was still running at the core's deadline; it may yet succeed.</summary>
        public const string FixPending = "pending";

        public static string CleanupStatus(FirewallStatus status)
        {
            if (status == null || status.rule == "conflict" || status.discovery == "conflict" || status.mdns == "conflict")
                return "unverified";
            return status.managed ? "incomplete" : FixDone;
        }

        private const string TrustedOnly = "trusted_only";
        private const string OpenPublic = "open_public";

        public static bool Ready(FirewallStatus status, bool mdns) =>
            Matches(status, mdns, false) || Matches(status, mdns, true);

        public static bool Matches(FirewallStatus status, bool mdns, bool allowPublic)
        {
            if (status == null) return false;
            var expected = allowPublic ? OpenPublic : status.public_network == On ? TrustedOnly : RuleOpen;
            return status.rule == expected && status.discovery == expected
                && status.mdns == (mdns ? expected : Off);
        }

        public static int ConfirmMigration(IWin32Window owner, FirewallStatus status)
        {
            if (status == null || status.legacy_port == 0) return 0;
            return MessageBox.Show(owner,
                $"An unmarked MusicBee Remote rule allows TCP {status.legacy_port}. "
                + "Let this installation manage it and remove it on uninstall? Choose No to leave it untouched.",
                "Windows Firewall", MessageBoxButtons.YesNo, MessageBoxIcon.Warning,
                MessageBoxDefaultButton.Button2) == DialogResult.Yes ? status.legacy_port : 0;
        }

        public static string Summary(FirewallStatus status, int port)
        {
            if (status == null) return "Windows Firewall status unavailable.";
            var summary = $"TCP {port} — {DescribeRule(status.rule)}"
                + Environment.NewLine + "UDP 45345 — " + DescribeRule(status.discovery)
                + Environment.NewLine + "mDNS 5353 — " + DescribeRule(status.mdns);
            if (status.firewall == Off) summary += Environment.NewLine + "Windows Firewall is off.";
            if (status.public_network == On) summary += Environment.NewLine + "A Public network is active.";
            return summary;
        }

        private static string DescribeRule(string rule)
        {
            switch (rule)
            {
                case "unmanaged": return "managed elsewhere";
                case "legacy": return "previous rule needs confirmation";
                case OpenPublic: return "allowed including Public";
                case TrustedOnly:
                case FirewallStates.RuleOpen: return "Private and Domain only";
                case FirewallStates.RuleMissing: return "missing";
                case FirewallStates.RuleDisabled: return "disabled";
                case FirewallStates.RuleBlocking: return "not allowing inbound traffic";
                case FirewallStates.RuleOtherProfile: return "network profile mismatch";
                case FirewallStates.RuleOtherPort: return "wrong port or protocol";
                case FirewallStates.Off: return "off";
                case "obsolete": return "unused rule needs removal";
                case "other_scope": return "application or subnet mismatch";
                default: return "check for conflicting rules";
            }
        }
    }
}
