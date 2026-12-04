-- Models are managed in SQLite so the UI can create, edit and delete them.
-- The first start copies every model out of the TTL files into these tables (see models.rs); from then on the
-- tables are the source of truth and the matching TTL triples are ignored. Price, planned and produced units
-- stay in model_facts.

CREATE TABLE models (
    iri TEXT NOT NULL PRIMARY KEY
);

-- Every model IRI that came from the TTL files, kept after a delete so its leftover TTL triples stay hidden.
CREATE TABLE model_seed (
    iri TEXT NOT NULL PRIMARY KEY
);

-- Asserted triples about a model: (model, predicate IRI, object, iri or literal, literal datatype).
CREATE TABLE model_triples (
    model_iri TEXT NOT NULL,
    predicate TEXT NOT NULL,
    object    TEXT NOT NULL,
    is_iri    INTEGER NOT NULL,
    datatype  TEXT,
    PRIMARY KEY (model_iri, predicate, object)
);
