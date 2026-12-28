+++
name = "Bash"

[limits]
timeout_ms = 10000
max_timeout_ms = 30000
output_bytes = 30000
retain_bytes = 200000

[params]
command = "The command to run."
timeout = "Foreground wait in milliseconds: {{timeout_ms}} by default, at most {{max_timeout_ms}}."
background = "Return a job ID at once."
+++

Runs `bash -lc` in this chat's own folder, inside a sandbox: a fresh shell per call, stdin closed, stdout and stderr interleaved. Use it to calculate, to analyse data, and to make or convert files.

- Only this folder can be written, and it lasts as long as the chat. The person's files, desktop and programs are out of reach, and so is the network: nothing can be downloaded or installed, and symbolic links cannot be made. Pages and files from the web come from `{{web_fetch_tool}}`.
- Python 3 is there with numpy, pandas, matplotlib, sympy, openpyxl, python-docx, python-pptx, pypdf, reportlab and pillow, beside `jq`, `rg`, `zip`, `unzip` and the usual command-line tools.
- A call waits up to `timeout`. A command still running by then, or started with `background`, becomes a `{{job_tool}}` job whose end is announced. Never wait with `sleep` or polling.
- Replies hold up to {{output_bytes}} bytes, and the whole output is in a log past that.
