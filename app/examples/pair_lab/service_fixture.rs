// Only compiled by the two test examples. The installed app exposes no test controls.
include!("../../src/service.rs");

impl Service {
    pub(super) fn test_lock(&self, locked: bool) {
        assert_eq!(self.state.role, Some(Role::Host));
        self.routing.lock().unwrap().session(locked);
    }
    pub(super) fn test_connection(&self) -> Option<&Connection> {
        self.peers.values().next().map(|p| &p.link.conn)
    }
}
