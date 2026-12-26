-- Which pools an installation has shown. One pool can be seen by several.
CREATE TABLE sightings (
    installation TEXT NOT NULL REFERENCES installations,
    pool TEXT NOT NULL REFERENCES pools,
    PRIMARY KEY(installation,pool)
) STRICT;

-- What the user said an allowance without a provider identity belongs to.
CREATE TABLE links (
    installation TEXT NOT NULL REFERENCES installations,
    allowance TEXT NOT NULL,
    pool TEXT NOT NULL REFERENCES pools,
    PRIMARY KEY(installation,allowance)
) STRICT;
