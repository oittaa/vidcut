# HDR metadata

- Dolby Vision through the GPU encoders, profiles 5 and 7, and exports where some pictures have none.
- HDR10+ after the HDR10+ of the source stops.
- HDR10+ in Manual: analyze each shot, and write one set of HDR10+ values for each shot.
- Measure how Analyze All Shots gives MaxCLL and MaxFALL. Then give Manual these values after its analysis. (Resolve GUI)
- The Dolby Vision display list in Manual: its item sets the mastering display. vidcut has no Dolby Vision grade.
- Measure Manual with an HLG output. vidcut writes no HDR metadata there.
