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
