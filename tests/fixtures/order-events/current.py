def field(event, name):
    """Look up a field without allowing extensions to shadow core data."""
    if name in event:
        return event[name]
    return event.get("extra", {})[name]
