using AwesomeAssertions;
using MusicBeePlugin.Ffi;
using MusicBeePlugin.Settings;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Settings
{
    public class FirewallStatesTests
    {
        [Theory]
        [InlineData("open", "open", true, true)]
        [InlineData("disabled", "open", true, false)]
        [InlineData("open", "other_profile", true, false)]
        [InlineData("open", "off", false, true)]
        [InlineData("open", "obsolete", false, false)]
        public void OpenTcpRequiresMatchingDiscoveryRules(string discovery, string mdns, bool enabled, bool ready)
        {
            var status = new FirewallStatus { rule = "open", discovery = discovery, mdns = mdns };
            FirewallStates.Ready(status, enabled).Should().Be(ready);
        }

        [Theory]
        [InlineData("trusted_only", "on", false, true)]
        [InlineData("trusted_only", "on", true, false)]
        [InlineData("open_public", "off", false, false)]
        [InlineData("open_public", "on", true, true)]
        [InlineData("other_profile", "on", false, false)]
        public void VerifyTheSelectedProfilesIndependentlyOfReachability(string rule, string network,
            bool allowPublic, bool matches)
        {
            var status = new FirewallStatus { rule = rule, discovery = rule, mdns = "off", public_network = network };
            FirewallStates.Matches(status, false, allowPublic).Should().Be(matches);
        }

        [Fact]
        public void CleanupRequiresVerifiedAbsenceOfOwnedRules()
        {
            FirewallStates.CleanupStatus(null).Should().Be("unverified");
            FirewallStates.CleanupStatus(new FirewallStatus { managed = true }).Should().Be("incomplete");
            FirewallStates.CleanupStatus(new FirewallStatus { discovery = "conflict" }).Should().Be("unverified");
            FirewallStates.CleanupStatus(new FirewallStatus { rule = "unmanaged" }).Should().Be("done");
        }
    }
}
