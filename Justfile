set shell := ["bash", "-cu"]

# List recipes
default:
    @just --list

# Typecheck the workspace
check:
    cargo check --workspace
