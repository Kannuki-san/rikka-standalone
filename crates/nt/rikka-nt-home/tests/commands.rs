use rikka_nt_home::{split_arguments, split_command};

#[test]
fn arguments_split_as_windows_does() {
    for (line, arguments) in [
        ("", &[][..]),
        ("one two", &["one", "two"]),
        (
            "\"C:\\Program Files\\a.exe\" -x",
            &["C:\\Program Files\\a.exe", "-x"],
        ),
        ("a\\\\b c\\\\\\\"d", &["a\\\\b", "c\\\"d"]),
        ("\"ends with\\\\\" next", &["ends with\\", "next"]),
        ("\"\" last\\", &["", "last\\"]),
    ] {
        assert_eq!(split_arguments(line), arguments, "{line}");
    }
}

#[test]
fn programs_are_found_in_commands() {
    for (command, program, rest) in [
        ("\"C:\\A B\\c.exe\" /S", "C:\\A B\\c.exe", "/S"),
        ("C:\\A B\\c.exe /S", "C:\\A B\\c.exe", "/S"),
        ("msiexec.exe /x {1}", "msiexec.exe", "/x {1}"),
        ("rundll32 a.dll,b", "rundll32", "a.dll,b"),
        ("C:\\x.executive\\c.exe", "C:\\x.executive\\c.exe", ""),
    ] {
        let split = split_command(command);
        assert_eq!(split, (program.to_owned(), rest.to_owned()), "{command}");
    }
}
