# Edit speed

- "Switch all clips off" with 30,000 clips takes 200 ms. It must take microseconds, not milliseconds.
  - The undo step turns each clip into JSON two times, before and after the edit. It only has to keep one switch for each clip.
  - The check after the edit and the edit itself are the next two large parts.

The test is `gui_speed -- edits` in [tools.md](../tools.md).
