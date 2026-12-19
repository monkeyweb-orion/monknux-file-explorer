//! Imprime as licenças das gramáticas e temas embutidos no binário.
//! Usado por `packaging/third-party-licenses.sh`.

fn main() {
    print!("{}", two_face::acknowledgement::listing().to_md());
}
