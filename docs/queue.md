# The queue of a site

Some work takes time, such as sending an email or making an invoice. Your app does not let the visitor wait for it. It writes
down what has to be done, and a second program does it a moment later. Each thing to do is a **job**, the line in which jobs
wait is the **queue**, and the program that does them is a **worker**.

An online shop is a good example. Somebody presses **Pay**, the page says thank you at once, and a worker sends the receipt.
When no worker runs, the shop still looks fine, but nobody gets a receipt. The **Queue** tab of a site shows that.

Each time you open **Queue**, Sokmo asks for a new reading. The last reading stays on the page until the answer comes.
While the page is open, Sokmo asks again every 15 seconds.

## The way of a job

The picture on the page goes from left to right, and from top to bottom on a phone:

1. **Your app** hands over a job.
2. **The jobs that wait** for a worker, and how long ago the oldest one came.
3. **The workers.** Each does one job after another.
4. **The jobs that failed.** They are kept, so that you can try them again.

The line to the workers is whole when they take the jobs. It is broken, with a red mark, when no worker runs or when jobs wait
in a queue that no worker takes. It is grey and dashed when Sokmo cannot see what happens there.

## What the sentence means

| The page says | What it means | What to do |
|---|---|---|
| The queue keeps up | The workers run, they take all the queues with waiting jobs, and the oldest waiting job came at most a minute ago | Nothing |
| No job waits | The workers run and no jobs are waiting or reserved | Nothing |
| No other job waits | Only reserved jobs remain. A worker took them but may have stopped | Check the worker log if the same jobs stay reserved |
| … but 3 jobs failed | These stay until you retry or delete them | Read the error, repair it, press **Retry** |
| No worker runs, so no job is done | All workers stopped | **Restart the workers**. If they stop again, read their log |
| 1 of 2 workers does not run | One worker stopped | **Restart the workers** |
| No worker takes jobs from the queue “reports” | Jobs wait in `reports` and the workers look in other queues | Add it under **Settings** |
| 12 jobs have not started yet | See below | Look into the log of the workers |
| Sokmo cannot see the jobs now | The server or its database could not give a reading | Check the server |
| Sokmo cannot see the jobs of this site | Sokmo cannot tell that it reads the table your app uses | Check the queue settings of the app |

**Jobs that have not started yet.** An app can hand over a job for later, such as a reminder for tomorrow. It waits in the same
place as a job that is late. Sokmo cannot tell the two apart yet, so it says only how long ago the oldest one came.

## What Sokmo cannot count

Sokmo counts waiting jobs in the `jobs` table of the site's database. If the app may use another table or database,
Sokmo cannot tell how many jobs wait. It can still show the workers and any failed jobs it finds.

In Redis, Amazon SQS and other places it shows whether the workers run, and
the failed jobs when your app keeps them in its database. It does not say there that the queue keeps up. For the Redis that
Sokmo set up, the **Redis** tab shows the number of jobs. An app with Laravel Horizon has its own page for the details, and the
Queue tab shows how Horizon is.

Jobs that are done leave no trace in the database, so the page does not show how many there were.

## Change the workers

The number of workers and the queues that they take are under **Settings**. The order counts: with `high, default`, a worker
looks into `high` first. With no list, the workers use the app's default queue. For the database, `DB_QUEUE` sets its name.
Without that setting the name is `default`. If Sokmo cannot tell which queue the workers take, it shows how many jobs
wait without saying that the queue keeps up.

The workers start with the first deploy. Only then can you use **Restart**. After a restart Sokmo reads the worker states
again. A change of the code or of the environment usually restarts the workers for you.
