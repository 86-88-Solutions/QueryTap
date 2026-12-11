import os

import psycopg

url = os.environ["QT_URL"]
if os.environ.get("QT_CA"):
    url += "?sslmode=verify-full&sslrootcert=" + os.environ["QT_CA"]

with psycopg.connect(url) as conn:
    (answer,) = conn.execute("select %s::int + 1 as answer", (41,)).fetchone()
    assert answer == 42, answer
