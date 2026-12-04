-- Per-model seed inputs that used to be hardcoded by model name in seed.rs.
-- target_margin: contribution margin the finance seed solves the non-material cost for (NULL = default).
-- capacity_factor: annual capacity as a multiple of planned units (NULL = default 1.1).
ALTER TABLE model_facts ADD COLUMN target_margin REAL;
ALTER TABLE model_facts ADD COLUMN capacity_factor REAL;

UPDATE model_facts SET target_margin = 0.172 WHERE model_iri = 'http://example.org/volkswagen/Golf';
UPDATE model_facts SET target_margin = 0.168 WHERE model_iri = 'http://example.org/volkswagen/Passat';
UPDATE model_facts SET target_margin = 0.17 WHERE model_iri = 'http://example.org/volkswagen/Octavia';
UPDATE model_facts SET target_margin = 0.153 WHERE model_iri = 'http://example.org/volkswagen/ID4';
UPDATE model_facts SET target_margin = 0.152 WHERE model_iri = 'http://example.org/volkswagen/Enyaq';
UPDATE model_facts SET target_margin = 0.21 WHERE model_iri = 'http://example.org/volkswagen/A4';
UPDATE model_facts SET target_margin = 0.225 WHERE model_iri = 'http://example.org/volkswagen/Q5';
UPDATE model_facts SET target_margin = 0.154 WHERE model_iri = 'http://example.org/volkswagen/e-tron';
UPDATE model_facts SET target_margin = 0.31 WHERE model_iri = 'http://example.org/volkswagen/911';
UPDATE model_facts SET target_margin = 0.27 WHERE model_iri = 'http://example.org/volkswagen/Cayenne';
UPDATE model_facts SET target_margin = 0.165 WHERE model_iri = 'http://example.org/volkswagen/Taycan';
UPDATE model_facts SET target_margin = 0.36 WHERE model_iri = 'http://example.org/volkswagen/Huracan';
UPDATE model_facts SET target_margin = 0.33 WHERE model_iri = 'http://example.org/volkswagen/Urus';
UPDATE model_facts SET target_margin = 0.155 WHERE model_iri = 'http://example.org/volkswagen/RSeries';
UPDATE model_facts SET target_margin = 0.152 WHERE model_iri = 'http://example.org/volkswagen/TGX';
UPDATE model_facts SET capacity_factor = 1.0 WHERE model_iri = 'http://example.org/volkswagen/ID4';
UPDATE model_facts SET capacity_factor = 1.03 WHERE model_iri = 'http://example.org/volkswagen/Enyaq';
UPDATE model_facts SET capacity_factor = 1.0 WHERE model_iri = 'http://example.org/volkswagen/Taycan';
UPDATE model_facts SET capacity_factor = 1.01 WHERE model_iri = 'http://example.org/volkswagen/e-tron';
UPDATE model_facts SET capacity_factor = 1.12 WHERE model_iri = 'http://example.org/volkswagen/Golf';
UPDATE model_facts SET capacity_factor = 1.15 WHERE model_iri = 'http://example.org/volkswagen/Octavia';
UPDATE model_facts SET capacity_factor = 1.08 WHERE model_iri = 'http://example.org/volkswagen/Q5';
