use crate::cli::args::SupportAction;

pub(crate) fn open_support(action: SupportAction) {
    let url = match action {
        SupportAction::Github | SupportAction::Donate => "https://github.com/ZICKOr",
    };

    if crate::alphacode_base::auth::browser_suppressed(false) || open::that(url).is_err() {
        println!("{url}");
    }
}
