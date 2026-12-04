//! Making an RPC Store: an address that is no URI is refused before any connection is tried.

use snailbox_tonic::RpcStore;

#[test]
fn an_address_that_is_no_uri_is_refused() {
    let error = RpcStore::new("not an address")
        .err()
        .expect("the address is refused");

    assert_eq!(error.to_string(), "not an address is not a server address");
}
