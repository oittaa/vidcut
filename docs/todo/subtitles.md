# Subtitles

- Nemotron diarization with up to 8 speakers.
- Qwen3-ASR with word times, as the default model for English.
- Measure the Qwen3-ASR cue starts and GPU memory with transcribe.cpp 0.5.2.
- Update Word Timings for one cue.
- Read `.srtx` files.
- The end of the timeline counts the subtitle cues, as in Resolve. Now a cue after the last clip does not make the timeline longer.
