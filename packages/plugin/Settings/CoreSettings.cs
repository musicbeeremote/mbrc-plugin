using System.Collections.Generic;

namespace MusicBeePlugin.Settings
{
    /// <summary>
    ///     A read-only C# reflection of the Rust-owned settings
    ///     (<c>core_settings.json</c>), obtained via <c>mbrc_read_settings</c>. The
    ///     Rust core is the single source of truth; this snapshot is refreshed at
    ///     init and after an apply, and the host reads settings from it instead of
    ///     keeping a parallel store. Property names are the JSON keys.
    /// </summary>
    public sealed class CoreSettings
    {
        public int port { get; set; } = 3000;

        /// <summary>Address filter mode: <c>all</c> / <c>range</c> / <c>specific</c>.</summary>
        public string filter_mode { get; set; } = "all";

        /// <summary>Range mode: base IPv4 (its last octet is the low bound).</summary>
        public string base_ip { get; set; } = "";

        /// <summary>Range mode: inclusive high end of the allowed last octet.</summary>
        public int last_octet_max { get; set; } = 254;

        /// <summary>Specific mode: exact addresses and/or CIDR blocks allowed.</summary>
        public List<string> allowed_addresses { get; set; } = new List<string>();

        /// <summary>Whether the host adds a Windows firewall rule on save.</summary>
        public bool update_firewall { get; set; }
        public bool firewall_public { get; set; }

        /// <summary>Core log verbosity: <c>info</c> / <c>debug</c> / <c>trace</c>.</summary>
        public string log_level { get; set; } = "info";

        /// <summary>
        ///     Whether the plugin also advertises itself over mDNS / DNS-SD
        ///     (Bonjour). Additive to the custom UDP discovery, which is
        ///     unaffected either way, so this is safe to turn off.
        /// </summary>
        public bool mdns_enabled { get; set; } = true;

        /// <summary>
        ///     Whether the command port also serves the embedded web remote over
        ///     HTTP and WebSocket. The JSON protocols are unaffected either way.
        /// </summary>
        public bool web_enabled { get; set; } = true;

        /// <summary>
        ///     Whether a browser or V6 app must pair before it can do anything. Off
        ///     admits every client that can reach the port.
        /// </summary>
        public bool web_auth_required { get; set; }

        /// <summary>
        ///     With pairing on, whether V4/V5 apps may connect unpaired. They have no
        ///     way to pair, so off refuses them.
        /// </summary>
        public bool allow_unpaired_legacy_clients { get; set; } = true;

        /// <summary>
        ///     Whether the core checks for a newer release on its own. Off by
        ///     default: an automatic check is an unprompted request to github.com.
        ///     The panel's "Check now" button works regardless of this.
        /// </summary>
        public bool update_check_enabled { get; set; }

        /// <summary>Release channel: <c>stable</c>, or <c>testing</c> to also be offered pre-releases.</summary>
        public string update_channel { get; set; } = "stable";

        /// <summary>
        ///     Whether the core downloads artist pictures. Off by default: it sends
        ///     the names MusicBee has no picture for to MusicBrainz and Wikimedia. Applied live.
        /// </summary>
        public bool artist_images_enabled { get; set; }

        /// <summary>The disk the stored artist pictures may use, in MiB. Applied live.</summary>
        public int artist_images_budget_mb { get; set; } = 100;

        /// <summary>Whether MusicBee is asked for its own artist thumbnail. Applied live.</summary>
        public bool artist_images_musicbee { get; set; } = true;

        /// <summary>Whether MusicBee's cached backdrops are read when it has no thumbnail. Applied live.</summary>
        public bool artist_images_backdrops { get; set; }

        /// <summary>Whether MusicBrainz and Wikimedia are asked for what MusicBee has none of. Applied live.</summary>
        public bool artist_images_web { get; set; } = true;
    }
}
