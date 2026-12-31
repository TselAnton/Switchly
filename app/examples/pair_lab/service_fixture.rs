// Only compiled by the two test examples. The installed app exposes no test controls.
include!("../../src/service.rs");

impl Service {
    pub(super) fn restoring(&self) -> bool {
        self.restore.pending()
    }
    pub(super) fn test_lock(&self, locked: bool) {
        assert!(self.state.role.is_some());
        self.routing.lock().unwrap().session(locked);
    }
    pub(super) fn test_connection(&self) -> Option<&Connection> {
        self.peers.values().next().map(|p| &p.link.conn)
    }
}
