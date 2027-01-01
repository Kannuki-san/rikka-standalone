+++
name = "Agent"

[limits]
most = 8

[params]
tasks = "1 to {{most}} agents to start or continue."
label = "Short name shown to the person; required for new agents."
task = "Self-contained brief: objective, scope, relevant paths and facts, expected report."
job = "An existing agent's job ID; omit to start a new one."
model = "An agent model from the environment; omit for this conversation's."
effort = "Reasoning effort, clamped to the model's range; omit to match this conversation."
+++

Starts or continues agents and returns their job IDs at once. Read each report with `{{job_tool}}` after its completion notice; never guess unread results.

- New agents get the project instructions, not this conversation.
- Agents share the project folder: give them disjoint edit scopes. They cannot delegate or ask the person.
- Each agent has a screen, browser and apps of its own, which close when it reports; only the browser's sign-ins are shared. Agents can work on screens side by side, but one never sees what another has open: pass on addresses and saved files.
- Set `model` or `effort` only when the person or project instructions ask. Both take effect when an agent starts: a running agent ignores them, a reported one resumes on them.
- With `job`, `task` reaches a running agent at its next step or resumes an ended one with its history; use it for changed briefs and partial, empty or stopped runs. Name each job once per call.
