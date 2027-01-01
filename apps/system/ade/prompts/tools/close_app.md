+++
name = "CloseApp"

[params]
apps = "Kit names of the apps, such as `Browser` or `Modeler`."
discard = "Close them even with unsaved changes, which are then lost; false by default."
+++

Closes apps you opened for yourself; `Browser` closes with all its tabs. Close each app as soon as neither you nor the person needs it any more, but leave open what you ask the person to look at or work in. The next call of its tools opens it again, without the files or pages it had.

An app that neither you nor the person uses for a while closes by itself, unless it has unsaved changes. Its next reply then tells you so and names what was open.
