# A supply contract includes every model that uses a component the contract covers.
# The contracts A-box lists these links by hand for the original models; this rule keeps them true for
# models created later in the UI. Links already asserted are not repeated.

PREFIX vw: <http://example.org/volkswagen/>

INSERT { GRAPH <http://example.org/volkswagen/graph/inferred> { ?k vw:contractIncludesModel ?m } }
WHERE {
  ?k a vw:SupplyContract ; vw:contractCoversComponent ?c .
  ?m a vw:Model ; vw:hasComponent ?c .
  FILTER NOT EXISTS { ?k vw:contractIncludesModel ?m }
}
