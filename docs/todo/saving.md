# Saving edits to the project file

- A save takes in every edit that arrives while it writes, and makes them safe on the disk only when there is a gap. Edits sent without a pause (1,500 from a script took 14 s) are all lost in a crash before that gap. Limit how much one save takes in.
