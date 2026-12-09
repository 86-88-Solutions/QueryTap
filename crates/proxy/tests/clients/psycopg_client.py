import os

import psycopg

with psycopg.connect(os.environ["QT_URL"]) as conn:
    (answer,) = conn.execute("select %s::int + 1 as answer", (41,)).fetchone()
    assert answer == 42, answer
