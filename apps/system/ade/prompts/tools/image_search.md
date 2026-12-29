+++
name = "ImageSearch"
deferred = true

[params]
query = "What the picture shows, in a few specific words. English finds the most; add words like \"transparent\", \"reference sheet\" or \"4k\" when they matter."
keep = "Numbers of an earlier answer for the same `query` to download at full size."
+++

Finds pictures on the web: a numbered sheet of small copies with their titles, sizes and pages. Look at the sheet, then call again with the same `query` and `keep` to get the ones you need as files. They land in `.rikka/works/found`, and `sources.md` there records the page of each.

Found pictures belong to someone. Use them as reference or as placeholders, and when one ends up in finished work, tell the person where it comes from and that its licence is theirs to check.
