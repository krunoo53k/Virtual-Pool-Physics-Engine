# pool-rules

The server-authoritative BCA eight-ball judge and the rack/state folding that
applies its ruling. The canonical fixtures in `tests/fixtures/rules/` live in
this repository so neither side can claim the other's fixtures are stale.

A miscue fouls only when the shooter declares it intentional
(`ShotParams::intentional_miscue`): under the WPA World Standardized Rules an
intentional miscue is unsportsmanlike conduct (definition 8.18, under 6.16(c)),
while an accidental tip slip is not an enumerated foul.
