fn main() -> Result<(), Box<dyn std::error::Error>> {
    computer_host::host_cli(std::env::args().skip(1).collect())
}
