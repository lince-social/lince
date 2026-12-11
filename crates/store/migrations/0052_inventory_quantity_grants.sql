-- A grant covers exactly one owner's stock dimensions and one balance field.
-- The canonical serialized lot includes resource, unit, scale, custodian and location.
CREATE TABLE inventory_quantity_grant (
    owner TEXT NOT NULL REFERENCES record(uid),
    viewer TEXT NOT NULL REFERENCES record(uid),
    stock TEXT NOT NULL,
    bucket TEXT NOT NULL,
    PRIMARY KEY (owner, viewer, stock, bucket)
) STRICT;
