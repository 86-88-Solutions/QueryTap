import os

import pymysql

ca = os.environ.get("QT_CA")
conn = pymysql.connect(
    host="127.0.0.1",
    port=int(os.environ["QT_PORT"]),
    user=os.environ["QT_USER"],
    password=os.environ["QT_PASSWORD"],
    ssl={"ca": ca} if ca else None,
)
with conn.cursor() as cur:
    # PyMySQL fills %s in on the client, so the server sees a plain text query.
    cur.execute("select %s + 1 as answer", (41,))
    (answer,) = cur.fetchone()
    assert answer == 42, answer
conn.close()
