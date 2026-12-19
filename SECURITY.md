# Security Policy

Report security issues privately to Ribose at <open.source@ribose.com>.
Please do not open a public issue for a vulnerability until a fix is
released.

This crate parses untrusted input (content, layout specs, foreign
front-end formats); panics and unbounded allocations on malformed input are
treated as bugs. Fuzzing is encouraged.
