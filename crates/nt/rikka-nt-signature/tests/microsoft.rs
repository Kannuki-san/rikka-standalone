use rikka_nt_signature::{Digests, Error, Roots, check_carried};

use crate::support::{self, Purpose};

#[test]
fn others_are_not_microsoft() {
    let authority = support::Authority::new();
    let file = authority.sign(&support::program(b"driver"), Purpose::Hardware);
    let digests = Digests::of(&file).expect("an image");
    let checked = check_carried(&digests, &Roots::of_microsoft());
    assert_eq!(checked, Err(Error::NotTrusted));
}
