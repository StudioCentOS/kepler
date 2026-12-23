-- What an account leaves behind in a workspace that goes on without it (decision 0036).
--
-- Additive: two functions, no table changes and no row is touched when the migration runs. They walk the
-- catalogue of the database instead of a list, so a table added later is covered without a change here.

-- The condition that picks the rows of one organization ($1) in a table: by its own organization_id, or
-- through the tables it belongs to. NULL when it belongs to no organization.
CREATE FUNCTION kepler_rows_of_organization(target regclass, depth int DEFAULT 0)
RETURNS text LANGUAGE plpgsql STABLE AS $$
DECLARE
    link record;
    parent text;
    found_one text;
BEGIN
    IF target = 'organizations'::regclass THEN
        RETURN 'id = $1';
    END IF;
    IF EXISTS (SELECT 1 FROM pg_attribute
               WHERE attrelid = target AND attname = 'organization_id' AND NOT attisdropped) THEN
        RETURN 'organization_id = $1';
    END IF;
    IF depth > 4 THEN
        RETURN NULL;
    END IF;
    FOR link IN
        SELECT c.confrelid::regclass AS parent, here.attname AS here, there.attname AS there
        FROM pg_constraint c
        JOIN pg_attribute here ON here.attrelid = c.conrelid AND here.attnum = c.conkey[1]
        JOIN pg_attribute there ON there.attrelid = c.confrelid AND there.attnum = c.confkey[1]
        WHERE c.conrelid = target AND c.contype = 'f' AND cardinality(c.conkey) = 1
          AND c.confrelid NOT IN (target, 'users'::regclass)
        ORDER BY c.conname
    LOOP
        parent := kepler_rows_of_organization(link.parent, depth + 1);
        IF parent IS NOT NULL THEN
            found_one := concat_ws(' OR ', found_one,
                format('%I IN (SELECT %I FROM %s WHERE %s)', link.here, link.there, link.parent, parent));
        END IF;
    END LOOP;
    RETURN CASE WHEN found_one IS NULL THEN NULL ELSE '(' || found_one || ')' END;
END $$;

-- Takes the address, the id and the name of a person out of the rows of one organization. The address and
-- the id go wherever they are written. The name goes only where it says who did something: it may be a
-- common word. Rows of other organizations are never touched, since an address can be registered by
-- somebody it does not belong to.
CREATE FUNCTION kepler_erase_person(org uuid, person uuid, heir uuid, address text, called text)
RETURNS bigint LANGUAGE plpgsql AS $$
DECLARE
    gone constant text := 'Someone who left';
    -- Not inside a longer address: "a@b.co" is not in "ma@b.co" nor in "a@b.co.uk".
    pattern text := '(?<![[:alnum:]._%+-])' || regexp_replace(address, '([^[:alnum:]@])', '\\\1', 'g')
        || '(?![[:alnum:]-]|\.[[:alnum:]])';
    keys constant text := '(createdBy|createdByName|author|authorName|actor|actorName|decidedBy|'
        || 'decidedByName|requestedBy|requestedByName|approvedBy|proposedBy|verifiedBy|updatedBy|owner|userName)';
    quoted text := regexp_replace(to_json(called)::text, '([^[:alnum:]])', '\\\1', 'g');
    alone boolean := called <> '' AND NOT EXISTS (
        SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id
        WHERE m.organization_id = org AND u.id <> person AND u.name = called);
    cell record;
    rows_of text;
    changed bigint;
    total bigint := 0;
    cleaned text;
BEGIN
    FOR cell IN
        SELECT c.oid::regclass AS tab, a.attname AS col, format_type(a.atttypid, NULL) AS kind
        FROM pg_class c
        JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
        WHERE c.relkind = 'r' AND c.relnamespace = 'public'::regnamespace AND a.attgenerated = ''
          AND c.oid NOT IN ('users'::regclass, 'memberships'::regclass)
          AND format_type(a.atttypid, NULL) IN
              ('text', 'character varying', 'text[]', 'jsonb', 'json', 'uuid[]')
        ORDER BY 1, 2
    LOOP
        rows_of := kepler_rows_of_organization(cell.tab);
        CONTINUE WHEN rows_of IS NULL;
        IF cell.kind = 'uuid[]' THEN
            EXECUTE format('UPDATE %s SET %I = array_remove(%I, $2) WHERE %s AND $2 = ANY(%I)',
                cell.tab, cell.col, cell.col, rows_of, cell.col) USING org, person;
        ELSE
            cleaned := format('replace(regexp_replace(%I::text, $2, $3, ''gi''), $4, $5)', cell.col);
            EXECUTE format('UPDATE %s SET %I = (%s)::%s WHERE %s AND (%I::text ~* $2 OR position($4 in %I::text) > 0)',
                cell.tab, cell.col, cleaned, cell.kind, rows_of, cell.col, cell.col)
            USING org, pattern, gone, person::text, heir::text;
        END IF;
        GET DIAGNOSTICS changed = ROW_COUNT;
        total := total + changed;
        CONTINUE WHEN NOT alone;
        IF cell.kind IN ('text', 'character varying') AND cell.col IN
            ('created_by', 'created_by_name', 'author_name', 'decided_by_name', 'approved_by', 'actor') THEN
            EXECUTE format('UPDATE %s SET %I = $2 WHERE %s AND %I = $3', cell.tab, cell.col, rows_of, cell.col)
            USING org, gone, called;
        ELSIF cell.kind = 'jsonb' THEN
            EXECUTE format('UPDATE %s SET %I = regexp_replace(%I::text, $2, $3, ''g'')::jsonb WHERE %s AND %I::text ~ $2',
                cell.tab, cell.col, cell.col, rows_of, cell.col)
            USING org, '"' || keys || '": ' || quoted, '"\1": "' || gone || '"';
        ELSE
            CONTINUE;
        END IF;
        GET DIAGNOSTICS changed = ROW_COUNT;
        total := total + changed;
    END LOOP;
    RETURN total;
END $$;
