# untype-studio: the command line for scripts and agents

<untype-studio-cli>
<objective>
Set up untype studio, and do with recordings what its window does, from another program: every setting and every function that does not need a window.
</objective>

<command>
/Applications/untype-studio.app/Contents/MacOS/untype-studio COMMAND
(a symbolic link to it in a folder of the PATH works too)
</command>

<info>

`--help` prints all commands, `COMMAND --help` one of them. The help in the program is the reference; this document says what is not in it.

## Rules

- Results are JSON on standard output (`transcript` and `minutes show` print text with `--text`). Errors and progress go to standard error.
- Exit codes: 0 success, 64 usage, 78 missing or wrong configuration, 1 failure.
- A command never asks. What moves files to the Trash or writes new ones has `--dry-run`.
- `RECORDING` is the `id` that `list` prints, the path of a folder with one recording, or a recording's exact name. A part of a name is refused; `list --name` finds by part.
- The library is the one in the settings, or `--library DIR`. A recording outside it can be read and copied, not renamed, cut in place or moved to the Trash.
- Files that are in iCloud only are downloaded when a command needs them; `list` and `search` download nothing.

## Setting it up

```sh
S=/Applications/untype-studio.app/Contents/MacOS/untype-studio
$S settings list                         # every name, what it may hold, default, value
$S settings set UNTYPE_STUDIO_RECORDINGS_DIR ~/Recordings
printf %s "$KEY" | $S settings set ANTHROPIC_API_KEY --stdin
echo '{"UNTYPE_STUDIO_ASK_PROVIDER": "anthropic", "studio.minutesLanguage": "Greek"}' | $S settings apply
$S settings check                        # what each function still lacks
$S models download cohere
```

- Names in capitals are in `~/.tool-agents/untype-studio/.env`; a running studio takes them over at once. Names that begin with `studio.` are choices the app keeps in its preferences; an open window may show them only when the panel, or the studio, is opened again.
- A value is checked as the Settings window would: a choice must be one of its choices, a folder must exist. `settings apply` stores all or, when one is refused, none.
- The value of an API key is never printed. Give it with `--stdin`: arguments are seen by other programs.
- A setting that is not set is shown as not set (`isSet: false`), with its `default` beside it.
- `settings check` sends nothing: a key that a provider refuses shows only when it is used.
- Names that no pane shows are refused: options of the recorder the file came from, which nothing uses, and four second names of Ask's settings (`GEMINI_API_KEY`, `LITELLM_API_BASE`, `ANTHROPIC_FOUNDRY_API_KEY`, `ANTHROPIC_FOUNDRY_ENDPOINT`). They still work when written in the file by hand; `settings list` prints them under `otherNamesInFile`.
- The live transcription and recording settings are in the list because the Settings window has them; the studio does not record.

## What does what

| In the window | Command |
|---|---|
| Settings, all panes | `settings …`, `models …` |
| Sidebar: list, search | `list`, `search` |
| Rename, Rename After Minutes / Meeting | `rename --to`, `rename --after` |
| Move to Trash | `trash` |
| Join | `join-recordings`, or `join --name` |
| Remove Echo into a Copy | `clean-echo`, or `cut --remove-echo` |
| Transcript, editing a line | `transcript`, `line` |
| Speakers | `speakers --rename` |
| Info: meeting, line offset | `meeting find / link / unlink`, `timing --offset` |
| Echo delay by hand | `timing --echo-delay` |
| Cut: Export Copy, Remove from This Recording | `cut`, `cut --in-place` |
| Silence, Write to This Recording | `--silence`, with `--in-place` |
| New recording from a selection or channel | `extract` |
| Split the channels | `split-channels` |
| Remove a track | `remove-track` |
| Ask | `ask` |
| Minutes | `minutes write / show / delete` |
| Re-transcribe | `retranscribe` |
| Check for Updates | `update check` |
| All recordings against the calendar | `match-meetings` |

Only in the window: playback and what belongs to it (speed, Remove echo while listening, muting), the layout of the window, Show in Finder, and installing an update (`brew upgrade untype-studio` does it from outside).

## Good to know

- `ask` and `minutes write` send all transcripts of a recording, as the window does when it has just been opened. After a re-transcription the same words are there twice: name the one you want with `--transcript`.
- Each `ask` stands alone. In the window, a question also carries the last six of the session.
- `ask`, `minutes write` and `retranscribe` with a cloud provider cost money and send the text or the sound to it. No question is asked first.
- When the studio has the same recording open: choose Library ▸ Rescan (⌘R) after a change from outside. Correcting lines of one transcript in both places at once loses the changes of the one that saved first.
- `join`, `clean-echo` and `match-meetings` are the Swift app's commands and keep its rules: they find recordings by a part of the name (`--name`) and have no `--help` of their own.

</info>
</untype-studio-cli>
